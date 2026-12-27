#![windows_subsystem = "windows"]
mod codec;
use codec::{Format, Mode};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, RwLock, mpsc},
    thread,
};
use tao::{
    dpi::{LogicalSize, PhysicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::windows::{IconExtWindows, WindowBuilderExtWindows},
    window::{Icon, WindowBuilder},
};
use wry::{DragDropEvent, WebContext, WebViewBuilder, http::Response};

const UI: &str = include_str!("index.html");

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

fn scan(root: &Path, recursive: bool) -> (Vec<Input>, Vec<Value>) {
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
            if meta.file_attributes() & 0x400 != 0 {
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
        errors.push(json!({"name":root,"error":"未找到 PNG、JPEG 或 WebP 图片，请检查文件类型和子目录选项"}));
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
    let format = Format::from_path(path).context("请选择 PNG、JPEG 或 WebP 图片")?;
    ensure!(
        path.is_file() && path.metadata()?.len() <= 128 * 1024 * 1024,
        "请选择不超过 128 MiB 的图片文件"
    );
    let bytes = fs::read(path)?;
    let result = codec::compress(&bytes, format, mode)?;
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
    let mode_name = match mode {
        Mode::Smart => "智能压缩",
        Mode::Lossless => "像素无损",
        Mode::Compact => "小体积",
    };
    let row = json!({"name":input.label(),"w":result.width,"h":result.height,
        "ow":result.width,"oh":result.height,"saved":saved,"mode":mode_name,"format":format.name(),
        "before":bytes.len(),"after":result.bytes.len(),"method":result.method,"dest":dest.to_string_lossy()});
    Ok((row, dest))
}

enum Msg {
    Pick,
    PickFolder,
    Recursive(bool),
    Scanned(Vec<Input>, Vec<Value>, Mode),
    Add(Vec<PathBuf>),
    Open(usize),
    Retry(usize, Mode),
    Mode(Mode),
    Progress(String),
    Done(Value, Option<(Input, PathBuf)>),
}

fn gui(start: Vec<PathBuf>) -> Result<()> {
    let events = EventLoopBuilder::<Msg>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("图轻")
        .with_window_icon(Some(Icon::from_resource(
            101,
            Some(PhysicalSize::new(32, 32)),
        )?))
        .with_taskbar_icon(Some(Icon::from_resource(
            101,
            Some(PhysicalSize::new(64, 64)),
        )?))
        .with_inner_size(LogicalSize::new(1150., 790.))
        .with_min_inner_size(LogicalSize::new(790., 570.))
        .build(&events)?;
    let paths = Arc::new(RwLock::new(Vec::<PathBuf>::new()));
    let images = paths.clone();
    let proxy = events.create_proxy();
    let drag = proxy.clone();
    let worker = proxy.clone();
    let (tx, rx) = mpsc::channel::<(Input, Mode)>();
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
                "directory" => Msg::PickFolder,
                "recursive" => Msg::Recursive(true),
                "flat" => Msg::Recursive(false),
                "lossless" => Msg::Mode(Mode::Lossless),
                "compact" => Msg::Mode(Mode::Compact),
                "auto" => Msg::Mode(Mode::Smart),
                s => {
                    if let Some(id) = s.strip_prefix("open:").and_then(|x| x.parse().ok()) {
                        Msg::Open(id)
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
        })
        .build(&window)?;
    let scanner = events.create_proxy();
    let mut originals: Vec<Input> = vec![];
    let mut recursive = true;
    let mut mode = Mode::Smart;
    let mut pending = 0usize;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let _keep_alive = (&window, &ctx);
        let send = |data: Value| {
            let _ = view.evaluate_script(&format!("receive({data})"));
        };
        let mut job_mode = mode;
        let mut jobs = Vec::new();
        let items = match event {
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
                    drop(previews.take());
                    *flow = ControlFlow::Exit;
                }
                return;
            }
            Event::UserEvent(Msg::Mode(v)) => {
                mode = v;
                return;
            }
            Event::UserEvent(Msg::Recursive(v)) => {
                recursive = v;
                return;
            }
            Event::UserEvent(Msg::PickFolder) => rfd::FileDialog::new()
                .set_parent(&window)
                .set_title("选择包含 PNG 图片的文件夹")
                .pick_folder()
                .into_iter()
                .collect(),
            Event::UserEvent(Msg::Scanned(files, errors, m)) => {
                pending = pending.saturating_sub(1);
                job_mode = m;
                jobs = files;
                for err in errors {
                    send(json!({"item":err,"pending":pending+jobs.len()}));
                }
                vec![]
            }
            Event::UserEvent(Msg::Pick) => rfd::FileDialog::new()
                .set_parent(&window)
                .set_title("选择图片，可多选")
                .add_filter("支持的图片", Format::EXTENSIONS)
                .pick_files()
                .unwrap_or_default(),
            Event::UserEvent(Msg::Add(files)) => files,
            Event::UserEvent(Msg::Retry(id, retry_mode)) => {
                job_mode = retry_mode;
                // The original always occupies the even slot before a preview.
                if id % 2 != 1 {
                    return;
                }
                jobs.extend(originals.get(id / 2).cloned());
                vec![]
            }
            Event::UserEvent(Msg::Open(id)) => {
                if let Some(path) = paths.read().unwrap().get(id).and_then(|p| p.parent()) {
                    let _ = Command::new("explorer.exe").arg(path).spawn();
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
                    row["original"] = json!(format!("http://cover.localhost/{id}"));
                    row["result"] = json!(format!("http://cover.localhost/{}", id + 1));
                    row["id"] = json!(id + 1);
                }
                send(json!({"item":row,"pending":pending}));
                return;
            }
            _ => return,
        };
        let mut scanning = false;
        for path in items {
            if path.is_dir() {
                pending += 1;
                scanning = true;
                let sender = scanner.clone();
                thread::spawn(move || {
                    let (files, errors) = scan(&path, recursive);
                    let _ = sender.send_event(Msg::Scanned(files, errors, job_mode));
                });
            } else {
                jobs.push(Input::single(path));
            }
        }
        for file in jobs {
            if tx.send((file, job_mode)).is_ok() {
                pending += 1;
            }
        }
        send(json!({"pending":pending,"scanning":scanning}));
    })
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
        rfd::MessageDialog::new()
            .set_title("无法打开图轻")
            .set_description(format!("{e}\n请检查 Microsoft Edge WebView2 运行时。"))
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
            "child/已压缩/cache.png",
            "已压缩/a.PNG",
            "ignore.txt",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, b"keep")?;
        }
        let (files, errors) = scan(root, true);
        assert!(errors.is_empty());
        assert_eq!(files.len(), 5);
        assert_eq!(scan(root, false).0.len(), 2);
        let saved = save(&files[0], b"image")?;
        assert_eq!(saved, root.join("已压缩/a (2).png"));
        assert_eq!(save(&files[1], b"image")?, root.join("已压缩/child/a.png"));
        for (src, dest) in [
            ("child/封面.JPG", "已压缩/child/封面.jpg"),
            ("child/封面.JPEG", "已压缩/child/封面.jpeg"),
            ("封面.WebP", "已压缩/封面.webp"),
        ] {
            let input = files.iter().find(|f| f.path == root.join(src)).unwrap();
            assert_eq!(save(input, b"image")?, root.join(dest));
        }
        assert_eq!(fs::read(root.join("已压缩/a.PNG"))?, b"keep");
        assert_eq!(scan(root, true).0.len(), 5);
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
