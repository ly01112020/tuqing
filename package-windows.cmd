@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
set "toolchain=+stable-x86_64-pc-windows-msvc"
set "target=x86_64-pc-windows-msvc"
set "tempzip="
if not defined TUQING_DIST_DIR set "TUQING_DIST_DIR=dist"

rem cargo pkgid ends in #version or #tuqing@version.
set "version="
for /f "tokens=2 delims=#" %%v in ('cargo %toolchain% pkgid --locked') do set "version=%%v"
if not defined version goto failed
set "version=%version:tuqing@=%"
set "name=tuqing-v%version%-windows-x64.zip"

set "CFLAGS_x86_64_pc_windows_msvc=/MT"
cargo %toolchain% rustc --locked --release --bin tuqing --target %target% --target-dir target -- -C target-feature=+crt-static
if errorlevel 1 goto failed

if not exist "%TUQING_DIST_DIR%\" mkdir "%TUQING_DIST_DIR%"
if errorlevel 1 goto failed
set "archive=%TUQING_DIST_DIR%\%name%"
set "tempzip=%TUQING_DIST_DIR%\.%RANDOM%-%RANDOM%-%name%"
tar.exe -a -cf "%tempzip%" README.md LICENSE codec-NOTICES imagequant-COPYRIGHT libwebp-COPYING libwebp-PATENTS -C "target\%target%\release" tuqing.exe
if errorlevel 1 goto failed
move /y "%tempzip%" "%archive%" >nul
if errorlevel 1 goto failed
echo Created "%archive%"
popd
exit /b 0

:failed
if defined tempzip if exist "%tempzip%" del /q "%tempzip%"
echo Windows packaging failed. 1>&2
popd
exit /b 1
