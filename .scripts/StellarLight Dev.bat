@echo off
setlocal EnableExtensions
cd /d "%~dp0.."
title StellarLight - Dev Mode
rem Own settings (WLED address 127.0.0.1) and own identifier, so it runs beside the installed app.
set "APPDATA=%CD%\.dev-data"
call node_modules\.bin\tauri.cmd dev --config src-tauri/tauri.dev.conf.json
