@echo off
chcp 65001 >nul
cd /d "%~dp0"
rem Запуск з вихідного коду: дані беруться з папки проєкту, а не з target\debug
set DZVINKY_HOME=%~dp0
cargo run --offline
