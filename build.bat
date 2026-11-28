@echo off
chcp 65001 >nul
cd /d "%~dp0"
echo Збираю release-версію...
cargo build --release --offline
if errorlevel 1 (
  echo Помилка збірки.
  pause
  exit /b 1
)
copy /y "target\release\dzvinky.exe" "dzvinky.exe" >nul
echo Готово: dzvinky.exe
pause
