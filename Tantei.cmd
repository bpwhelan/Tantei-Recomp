@echo off
setlocal
if exist "%~dp0Tantei.exe" (
    "%~dp0Tantei.exe" %*
) else (
    cargo run --locked --release --manifest-path "%~dp0Cargo.toml" -- --root "%~dp0." %*
)
exit /b %errorlevel%
