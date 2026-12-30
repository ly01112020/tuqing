#![cfg_attr(windows, windows_subsystem = "windows")]
mod codec;
#[cfg(windows)]
mod picker;
mod service;
use codec::{Format, Mode};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, RwLock, mpsc},
    thread,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
#[cfg(windows)]
use tao::{
    dpi::PhysicalSize,
    platform::windows::{IconExtWindows, WindowBuilderExtWindows},
    window::Icon,
};
use wry::{DragDropEvent, WebContext, WebViewBuilder, http::Response};

const UI: &str = include_str!("index.html");
#[cfg(windows)]
const PREVIEW_BASE: &str = "http://cover.localhost";
#[cfg(not(windows))]
const PREVIEW_BASE: &str = "cover://localhost";
#[cfg(windows)]
const FILE_MANAGER: &str = "explorer.exe";
#[cfg(target_os = "macos")]
const FILE_MANAGER: &str = "open";
#[cfg(target_os = "linux")]
const FILE_MANAGER: &str = "xdg-open";

#[derive(Clone)]
struct Input {
    path: PathBuf,
    root: Option<PathBuf>,
}

impl Input {
    fn single(path: PathBuf) -> Self {
        Self { path, root: None }
    }
    fn label(&self) -> String {
        self.root
            .as_deref()
            .and_then(|root| self.path.strip_prefix(root).ok())
            .or_else(|| self.path.file_name().map(Path::new))
            .unwrap_or(&self.path)
            .to_string_lossy()
            .into_owned()
    }
    fn output_dir(&self) -> Result<PathBuf> {
        let parent = self.path.parent().context("找不到原图目录")?;
        match &self.root {
            Some(root) => Ok(root.join("已压缩").join(parent.strip_prefix(root)?)),
            None => Ok(parent.join("已压缩")),
        }
    }
}

enum Queued {
    Folder(PathBuf),
    File(Input, Option<Mode>),
}

impl Queued {
    fn path(&self) -> &Path {
        match self {
            Self::Folder(path) => path,
            Self::File(input, _) => &input.path,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Folder(_) => "文件夹",
            Self::File(_, Some(mode)) => mode_label(*mode),
            Self::File(_, None) => "图片",
        }
    }
}

fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Visual => "视觉优先",
        Mode::Smart => "智能压缩",
        Mode::Lossless => "像素无损",
        Mode::Compact => "小体积",
    }
}

fn stage_paths(queue: &mut Vec<Queued>, paths: Vec<PathBuf>) -> usize {
    let mut skipped = 0;
    let mut seen: HashSet<_> = queue.iter().map(|entry| entry.path().to_owned()).collect();
    for path in paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        match path.metadata() {
            Ok(meta) if meta.is_dir() => queue.push(Queued::Folder(path)),
            Ok(meta) if meta.is_file() && Format::from_path(&path).is_some() => {
                queue.push(Queued::File(Input::single(path), None));
            }
            _ => skipped += 1,
        }
    }
    skipped
}

type Job = (Input, Mode);

fn prepare(queue: Vec<Queued>, mode: Mode, recursive: bool) -> (Vec<Job>, Vec<Value>) {
    let mut jobs = Vec::new();
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for entry in queue {
        match entry {
            Queued::Folder(path) => {
                let (files, problems) = scan(&path, recursive);
                errors.extend(problems);
                jobs.extend(
                    files
                        .into_iter()
                        .filter(|input| seen.insert((input.path.clone(), mode)))
                        .map(|input| (input, mode)),
                );
            }
            Queued::File(input, selected_mode) => {
                let selected_mode = selected_mode.unwrap_or(mode);
                if seen.insert((input.path.clone(), selected_mode)) {
                    jobs.push((input, selected_mode));
                }
            }
        }
    }
    (jobs, errors)
}

fn scan(root: &Path, recursive: bool) -> (Vec<Input>, Vec<Value>) {
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;
    let mut dirs = vec![root.to_owned()];
    let mut files = Vec::new();
    let mut errors = Vec::new();
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(it) => it,
            Err(e) => {
                errors.push(json!({"name":dir,"error":e.to_string()}));
                continue;
            }
        };
        for entry in entries {
            let (path, meta) = match entry.and_then(|e| Ok((e.path(), e.metadata()?))) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(json!({"name":dir,"error":e.to_string()}));
                    continue;
                }
            };
            // Do not traverse junctions or symlinks.
            #[cfg(windows)]
            if meta.file_attributes() & 0x400 != 0 {
                continue;
            }
            #[cfg(not(windows))]
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if recursive && path.file_name().is_some_and(|s| s != "已压缩") {
                    dirs.push(path);
                }
            } else if meta.is_file() && Format::from_path(&path).is_some() {
                files.push(Input {
                    path,
                    root: Some(root.to_owned()),
                });
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    if files.is_empty() && errors.is_empty() {
        errors.push(json!({"name":root,"error":"未找到 PNG、JPEG、WebP 或 SVG 图片，请检查文件类型和子目录选项"}));
    }
    (files, errors)
}

fn save(input: &Input, bytes: &[u8]) -> Result<PathBuf> {
    let path = &input.path;
    let dir = input.output_dir()?;
    fs::create_dir_all(&dir)?;
    let stem = path.file_stem().context("文件名为空")?.to_string_lossy();
    let ext = path
        .extension()
        .context("文件缺少扩展名")?
        .to_ascii_lowercase();
    let ext = ext.to_string_lossy();
    for i in 1..=9999 {
        let name = if i == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem} ({i}).{ext}")
        };
        let dest = dir.join(name);
        match fs::File::create_new(&dest) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&dest);
                    return Err(e.into());
                }
                return Ok(dest);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("同名文件过多")
}

fn compress(input: &Input, mode: Mode, previews: Option<&Path>) -> Result<(Value, PathBuf)> {
    let path = &input.path;
    let format = Format::from_path(path).context("请选择 PNG、JPEG、WebP 或 SVG 图片")?;
    ensure!(
        path.is_file() && path.metadata()?.len() <= codec::MAX_INPUT_BYTES as u64,
        "请选择不超过 128 MiB 的图片文件"
    );
    let bytes = fs::read(path)?;
    let result = codec::process(&bytes, format, mode, None)?;
    let saved = result.bytes.len() < bytes.len();
    let dest = if saved {
        save(input, &result.bytes)?
    } else {
        let dir = previews.context("体积未减小，已保留原图")?;
        let ext = path
            .extension()
            .context("文件缺少扩展名")?
            .to_string_lossy();
        let mut preview = tempfile::Builder::new()
            .suffix(&format!(".{ext}"))
            .tempfile_in(dir)?;
        preview.write_all(&result.bytes)?;
        preview.keep()?.1
    };
    let mode_name = mode_label(mode);
    let row = json!({"name":input.label(),"w":result.width,"h":result.height,
        "ow":result.width,"oh":result.height,"saved":saved,"mode":mode_name,"format":format.name(),
        "before":bytes.len(),"after":result.bytes.len(),"method":result.method,"dest":dest.to_string_lossy()});
    Ok((row, dest))
}

enum Msg {
    Pick,
    #[cfg(not(windows))]
    PickFolders,
    Service(bool),
    Start,
    ClearQueue,
    ClearHistory,
    Remove(usize),
    Recursive(bool),
    Prepared(Vec<Job>, Vec<Value>),
    Add(Vec<PathBuf>),
    Open(usize),
    Retry(usize, Mode),
    Mode(Mode),
    Progress(String),
    Done(Value, Option<(Input, PathBuf)>),
}

fn gui(start: Vec<PathBuf>) -> Result<()> {
    let events = EventLoopBuilder::<Msg>::with_user_event().build();
    let window = WindowBuilder::new().with_title("图轻");
    #[cfg(windows)]
    let window = window
        .with_window_icon(Some(Icon::from_resource(
            101,
            Some(PhysicalSize::new(32, 32)),
        )?))
        .with_taskbar_icon(Some(Icon::from_resource(
            101,
            Some(PhysicalSize::new(64, 64)),
        )?));
    let window = window
        .with_inner_size(LogicalSize::new(1150., 790.))
        .with_min_inner_size(LogicalSize::new(790., 570.))
        .build(&events)?;
    let paths = Arc::new(RwLock::new(Vec::<PathBuf>::new()));
    let images = paths.clone();
    let proxy = events.create_proxy();
    let drag = proxy.clone();
    let worker = proxy.clone();
    let (tx, rx) = mpsc::channel::<Job>();
    let mut previews = Some(
        tempfile::Builder::new()
            .prefix("cover-preview-")
            .tempdir()?,
    );
    let preview_dir = previews.as_ref().unwrap().path().to_owned();
    thread::spawn(move || {
        for (path, mode) in rx {
            let name = path.label();
            if worker.send_event(Msg::Progress(name.clone())).is_err() {
                break;
            }
            let result = std::panic::catch_unwind(|| compress(&path, mode, Some(&preview_dir)))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("处理失败")));
            let msg = match result {
                Ok((row, dest)) => Msg::Done(row, Some((path, dest))),
                Err(e) => Msg::Done(json!({"name":name,"error":e.to_string()}), None),
            };
            if worker.send_event(msg).is_err() {
                break;
            }
        }
    });
    let mut ctx = WebContext::new(
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("CoverCompressor")),
    );
    let view = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_html(UI)
        .with_navigation_handler(|url| url == "about:blank" || url.starts_with("data:text/html"))
        .with_custom_protocol("cover".into(), move |_, req| {
            let id = req
                .uri()
                .path()
                .trim_start_matches('/')
                .parse::<usize>()
                .ok();
            let data = id.and_then(|i| {
                let path = images.read().ok()?.get(i).cloned()?;
                let format = Format::from_path(&path)?;
                Some((format.mime(), fs::read(path).ok()?))
            });
            let (status, mime, body) = match data {
                Some((mime, data)) => (200, mime, data),
                None => (404, "application/octet-stream", Vec::new()),
            };
            Response::builder()
                .header("Content-Type", mime)
                .header("Cache-Control", "no-store")
                .status(status)
                .body(Cow::Owned(body))
                .unwrap()
        })
        .with_drag_drop_handler(move |event| {
            if let DragDropEvent::Drop { paths, .. } = event {
                let _ = drag.send_event(Msg::Add(paths));
            }
            true
        })
        .with_ipc_handler(move |req| {
            let msg = match req.body().as_str() {
                "ready" => Msg::Add(start.clone()),
                "pick" => Msg::Pick,
                #[cfg(not(windows))]
                "pick-folders" => Msg::PickFolders,
                "service-on" => Msg::Service(true),
                "service-off" => Msg::Service(false),
                "start" => Msg::Start,
                "clear-queue" => Msg::ClearQueue,
                "clear-history" => Msg::ClearHistory,
                "recursive" => Msg::Recursive(true),
                "flat" => Msg::Recursive(false),
                "lossless" => Msg::Mode(Mode::Lossless),
                "compact" => Msg::Mode(Mode::Compact),
                "auto" => Msg::Mode(Mode::Smart),
                s => {
                    if let Some(id) = s.strip_prefix("open:").and_then(|x| x.parse().ok()) {
                        Msg::Open(id)
                    } else if let Some(id) = s.strip_prefix("remove:").and_then(|x| x.parse().ok())
                    {
                        Msg::Remove(id)
                    } else if let Some(id) = s.strip_prefix("smart:").and_then(|x| x.parse().ok()) {
                        Msg::Retry(id, Mode::Smart)
                    } else if let Some(id) = s.strip_prefix("compact:").and_then(|x| x.parse().ok())
                    {
                        Msg::Retry(id, Mode::Compact)
                    } else {
                        return;
                    }
                }
            };
            let _ = proxy.send_event(msg);
        });
    #[cfg(not(windows))]
    let view = view.with_initialization_script("window.separateFolderPicker = true;");
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        view.build_gtk(window.default_vbox().context("无法创建 GTK 容器")?)?
    };
    #[cfg(not(target_os = "linux"))]
    let view = view.build(&window)?;
    let background = events.create_proxy();
    let mut originals: Vec<Input> = vec![];
    let mut queue = Vec::new();
    let mut recursive = true;
    let mut mode = Mode::Smart;
    let mut pending = 0usize;
    let mut service: Option<service::Service> = None;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let _keep_alive = (&window, &ctx);
        let send = |data: Value| {
            let _ = view.evaluate_script(&format!("receive({data})"));
        };
        let show_queue = |queue: &[Queued], skipped: usize| {
            let rows: Vec<_> = queue.iter().map(|entry| {
                let path = entry.path();
                json!({
                    "name": path.file_name().unwrap_or(path.as_os_str()).to_string_lossy(),
                    "path": path.to_string_lossy(),
                    "kind": entry.kind(),
                })
            }).collect();
            send(json!({"queue":rows,"skipped":skipped}));
        };
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if pending == 0
                    || rfd::MessageDialog::new()
                        .set_title("退出图轻")
                        .set_description("仍有图片正在处理。退出将停止剩余任务，是否退出？")
                        .set_buttons(rfd::MessageButtons::YesNo)
                        .show()
                        == rfd::MessageDialogResult::Yes
                {
                    if let Some(server) = service.take() {
                        server.stop();
                    }
                    drop(previews.take());
                    *flow = ControlFlow::Exit;
                }
                return;
            }
            Event::UserEvent(Msg::Service(enabled)) => {
                if enabled && service.is_none() {
                    match service::Service::start() {
                        Ok(server) => service = Some(server),
                        Err(error) => {
                            send(json!({"service":{"error":format!("{error:#}")}}));
                            return;
                        }
                    }
                } else if !enabled && let Some(server) = service.take() {
                    server.stop();
                }
                send(json!({"service":{"url":service.as_ref().map(service::Service::url)}}));
            }
            Event::UserEvent(Msg::Mode(v)) => {
                mode = v;
                return;
            }
            Event::UserEvent(Msg::Recursive(v)) => {
                recursive = v;
                return;
            }
            #[cfg(windows)]
            Event::UserEvent(Msg::Pick) => match picker::pick(&window) {
                Ok(paths) if !paths.is_empty() => {
                    let _ = background.send_event(Msg::Add(paths));
                }
                Ok(_) => {}
                Err(error) => {
                    rfd::MessageDialog::new()
                        .set_parent(&window)
                        .set_title("无法选择图片或文件夹")
                        .set_description(error.to_string())
                        .set_level(rfd::MessageLevel::Error)
                        .show();
                }
            },
            #[cfg(not(windows))]
            Event::UserEvent(action @ (Msg::Pick | Msg::PickFolders)) => {
                let dialog = rfd::FileDialog::new().set_parent(&window);
                let paths = match action {
                    Msg::PickFolders => dialog.pick_folders(),
                    _ => dialog
                        .add_filter("图片", &["png", "jpg", "jpeg", "webp", "svg"])
                        .pick_files(),
                };
                if let Some(paths) = paths {
                    let _ = background.send_event(Msg::Add(paths));
                }
            }
            Event::UserEvent(Msg::Add(paths)) => {
                let skipped = stage_paths(&mut queue, paths);
                show_queue(&queue, skipped);
            }
            Event::UserEvent(Msg::Remove(id)) => {
                if id < queue.len() {
                    queue.remove(id);
                    show_queue(&queue, 0);
                }
            }
            Event::UserEvent(Msg::ClearQueue) => {
                queue.clear();
                show_queue(&queue, 0);
            }
            Event::UserEvent(Msg::ClearHistory) if pending == 0 => {
                originals.clear();
                let history = std::mem::take(&mut *paths.write().unwrap());
                if let Some(dir) = &previews {
                    clear_previews(&history, dir.path());
                }
                send(json!({"cleared":true}));
            }
            Event::UserEvent(Msg::Start) if pending == 0 && !queue.is_empty() => {
                let selected = std::mem::take(&mut queue);
                pending = 1;
                show_queue(&queue, 0);
                send(json!({"pending":pending,"scanning":true}));
                let sender = background.clone();
                thread::spawn(move || {
                    let (jobs, errors) = prepare(selected, mode, recursive);
                    let _ = sender.send_event(Msg::Prepared(jobs, errors));
                });
            }
            Event::UserEvent(Msg::Prepared(jobs, errors)) => {
                pending = pending.saturating_sub(1);
                for job in jobs {
                    if tx.send(job).is_ok() {
                        pending += 1;
                    }
                }
                for err in errors {
                    send(json!({"item":err,"pending":pending}));
                }
                send(json!({"pending":pending,"scanning":false}));
            }
            Event::UserEvent(Msg::Retry(id, retry_mode)) => {
                // The original always occupies the even slot before a preview.
                if id % 2 != 1 {
                    return;
                }
                if let Some(input) = originals.get(id / 2)
                    && !queue.iter().any(|entry| matches!(entry, Queued::File(other, Some(mode)) if other.path == input.path && *mode == retry_mode))
                {
                    queue.push(Queued::File(input.clone(), Some(retry_mode)));
                    show_queue(&queue, 0);
                }
            }
            Event::UserEvent(Msg::Open(id)) => {
                if let Some(path) = paths.read().unwrap().get(id).and_then(|p| p.parent()) {
                    let _ = Command::new(FILE_MANAGER).arg(path).spawn();
                }
                return;
            }
            Event::UserEvent(Msg::Progress(name)) => {
                send(json!({"current":name,"pending":pending}));
                return;
            }
            Event::UserEvent(Msg::Done(mut row, pair)) => {
                pending = pending.saturating_sub(1);
                if let Some((a, b)) = pair {
                    let mut paths = paths.write().unwrap();
                    let id = paths.len();
                    paths.extend([a.path.clone(), b]);
                    originals.push(a);
                    row["original"] = json!(format!("{PREVIEW_BASE}/{id}"));
                    row["result"] = json!(format!("{PREVIEW_BASE}/{}", id + 1));
                    row["id"] = json!(id + 1);
                }
                send(json!({"item":row,"pending":pending}));
                return;
            }
            _ => return,
        }
    })
}

fn clear_previews(history: &[PathBuf], preview_dir: &Path) {
    // Every output follows its original. Saved files outside our private temp directory stay.
    for path in history.iter().skip(1).step_by(2) {
        if path.parent() == Some(preview_dir) {
            let _ = fs::remove_file(path);
        }
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--batch") {
        args.next();
        let mode = match args.peek().and_then(|v| v.to_str()) {
            Some("--compact") => {
                args.next();
                Mode::Compact
            }
            Some("--lossless") => {
                args.next();
                Mode::Lossless
            }
            _ => Mode::Smart,
        };
        let mut failed = false;
        for path in args {
            let path = PathBuf::from(path);
            let (files, errors) = if path.is_dir() {
                scan(&path, true)
            } else {
                (vec![Input::single(path)], vec![])
            };
            failed |= !errors.is_empty();
            for f in files {
                failed |= compress(&f, mode, None).is_err();
            }
        }
        ensure!(!failed, "部分文件未生成");
    } else if let Err(e) = gui(args.map(PathBuf::from).collect()) {
        #[cfg(windows)]
        let description = format!("{e}\n请检查 Microsoft Edge WebView2 运行时。");
        #[cfg(not(windows))]
        let description = e.to_string();
        rfd::MessageDialog::new()
            .set_title("无法打开图轻")
            .set_description(description)
            .show();
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_and_collision() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path();
        for name in [
            "a.PNG",
            "child/a.PNG",
            "child/封面.JPG",
            "child/封面.JPEG",
            "封面.WebP",
            "child/图标.SvG",
            "child/已压缩/cache.png",
            "已压缩/a.png",
            "ignore.txt",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, b"keep")?;
        }
        let (files, errors) = scan(root, true);
        assert!(errors.is_empty());
        assert_eq!(files.len(), 6);
        assert_eq!(scan(root, false).0.len(), 2);
        let saved = save(&files[0], b"image")?;
        assert_eq!(saved, root.join("已压缩/a (2).png"));
        assert_eq!(save(&files[1], b"image")?, root.join("已压缩/child/a.png"));
        for (src, dest) in [
            ("child/封面.JPG", "已压缩/child/封面.jpg"),
            ("child/封面.JPEG", "已压缩/child/封面.jpeg"),
            ("封面.WebP", "已压缩/封面.webp"),
            ("child/图标.SvG", "已压缩/child/图标.svg"),
        ] {
            let input = files.iter().find(|f| f.path == root.join(src)).unwrap();
            assert_eq!(save(input, b"image")?, root.join(dest));
        }
        assert_eq!(fs::read(root.join("已压缩/a.png"))?, b"keep");
        assert_eq!(scan(root, true).0.len(), 6);
        Ok(())
    }
    #[test]
    fn empty_directory() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (files, errors) = scan(root.path(), true);
        assert!(files.is_empty());
        assert_eq!(errors.len(), 1);
        Ok(())
    }
    #[test]
    fn clearing_history_removes_only_temporary_outputs() -> Result<()> {
        let src = tempfile::tempdir()?;
        let temp = tempfile::tempdir()?;
        let original = src.path().join("input.png");
        let output = src.path().join("output.png");
        let preview = temp.path().join("preview.png");
        for path in [&original, &output, &preview] {
            fs::write(path, b"image")?;
        }
        clear_previews(
            &[
                original.clone(),
                output.clone(),
                original.clone(),
                preview.clone(),
            ],
            temp.path(),
        );
        assert!(!preview.exists());
        assert!(original.exists() && output.exists());
        Ok(())
    }
    #[test]
    fn larger_result_has_preview_only() -> Result<()> {
        let d = tempfile::tempdir()?;
        let preview = tempfile::tempdir()?;
        let mut bytes = vec![];
        {
            let mut enc = png::Encoder::new(&mut bytes, 1, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.set_compression(png::Compression::Default);
            let mut writer = enc.write_header()?;
            writer.write_image_data(&[62, 98, 173])?;
            writer.finish()?;
        }
        let path = d.path().join("test.png");
        fs::write(&path, &bytes)?;
        let (row, file) = compress(
            &Input::single(path.clone()),
            Mode::Lossless,
            Some(preview.path()),
        )?;
        assert_eq!(row["saved"], false);
        assert_eq!(row["ow"], 1);
        assert!(file.starts_with(preview.path()));
        assert!(!d.path().join("已压缩").exists());
        assert_eq!(fs::read(path)?, bytes);
        Ok(())
    }
}
