@echo off
chcp 65001 >nul
cd /d "%~dp0"

if not exist "dzvinky.exe" (
  echo Перший запуск: збираю програму, це може тривати кілька хвилин...
  cargo build --release --offline
  if errorlevel 1 (
    echo.
    echo Помилка збірки. Перевірте, чи встановлено Rust: https://rustup.rs
    pause
    exit /b 1
  )
  copy /y "target\release\dzvinky.exe" "dzvinky.exe" >nul
)

start "" "dzvinky.exe"
