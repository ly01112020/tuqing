@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
set "toolchain=+stable-x86_64-pc-windows-msvc"
set "target=x86_64-pc-windows-msvc"
set "tempzip="
set "tempwebview="
if not defined TUQING_DIST_DIR set "TUQING_DIST_DIR=dist"
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=target"
set "bin=%CARGO_TARGET_DIR%\%target%\release"
if "%~1"=="" goto build
if /i not "%~1"=="--installer" (
    echo Usage: package-windows.cmd [--installer] 1>&2
    goto failed
)
if not defined MAKENSIS if exist "%ProgramFiles(x86)%\NSIS\makensis.exe" set "MAKENSIS=%ProgramFiles(x86)%\NSIS\makensis.exe"
if not defined MAKENSIS if exist "%ProgramFiles%\NSIS\makensis.exe" set "MAKENSIS=%ProgramFiles%\NSIS\makensis.exe"
if not defined MAKENSIS set "MAKENSIS=makensis.exe"
"%MAKENSIS%" /VERSION >nul 2>&1
if errorlevel 1 (
    echo NSIS 3 is required for --installer. Set MAKENSIS to the path of makensis.exe. 1>&2
    goto failed
)
:build
rem cargo pkgid ends in #version or #tuqing@version.
set "version="
for /f "tokens=2 delims=#" %%v in ('cargo %toolchain% pkgid --locked') do set "version=%%v"
if not defined version goto failed
set "version=%version:tuqing@=%"
set "name=tuqing-v%version%-windows-x64.zip"

set "CFLAGS_x86_64_pc_windows_msvc=/MT"
cargo %toolchain% rustc --locked --release --bin tuqing --target %target% -- -C target-feature=+crt-static
if errorlevel 1 goto failed

if not exist "%TUQING_DIST_DIR%\" mkdir "%TUQING_DIST_DIR%"
if errorlevel 1 goto failed
set "archive=%TUQING_DIST_DIR%\%name%"
set "tempzip=%TUQING_DIST_DIR%\.%RANDOM%-%RANDOM%-%name%"
tar.exe -a -cf "%tempzip%" README.md LICENSE codec-NOTICES imagequant-COPYRIGHT libwebp-COPYING libwebp-PATENTS -C "%bin%" tuqing.exe
if errorlevel 1 goto failed
move /y "%tempzip%" "%archive%" >nul
if errorlevel 1 goto failed
echo Created "%archive%"
if "%~1"=="" goto done
set "setup=%TUQING_DIST_DIR%\tuqing-v%version%-windows-x64-setup.exe"
set "webviewdir=%CARGO_TARGET_DIR%\webview2"
if not exist "%webviewdir%\" mkdir "%webviewdir%"
if errorlevel 1 goto failed
set "webview=%webviewdir%\MicrosoftEdgeWebview2Setup.exe"
if exist "%webview%" goto webview_ready
where curl.exe >nul 2>&1
if errorlevel 1 (
    echo curl.exe is required to download Microsoft's WebView2 Bootstrapper. 1>&2
    goto failed
)
set "tempwebview=%webviewdir%\.MicrosoftEdgeWebview2Setup-%RANDOM%-%RANDOM%.exe"
curl.exe --fail --location --retry 3 "https://go.microsoft.com/fwlink/p/?LinkId=2124703" --output "%tempwebview%"
if errorlevel 1 goto failed
move /y "%tempwebview%" "%webview%" >nul
if errorlevel 1 goto failed
set "tempwebview="
:webview_ready
"%MAKENSIS%" /V2 /NOCD /INPUTCHARSET UTF8 "/DVERSION=%version%" "/DOUTPUT=%setup%" "/DBINARY=%bin%\tuqing.exe" "/DWEBVIEW2_BOOTSTRAPPER=%webview%" scripts\windows-installer.nsi
if errorlevel 1 goto failed
echo Created "%setup%"
:done
popd
exit /b 0

:failed
if defined tempzip if exist "%tempzip%" del /q "%tempzip%"
if defined tempwebview if exist "%tempwebview%" del /q "%tempwebview%"
echo Windows packaging failed. 1>&2
popd
exit /b 1
