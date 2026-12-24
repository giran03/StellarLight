@echo off
setlocal EnableExtensions
cd /d "%~dp0.."
title StellarLight - Build Installer
if not exist "node_modules\" call npm ci || exit /b 1
rem Keeps the builder's user folder out of the app file.
set "CARGO_ENCODED_RUSTFLAGS=--remap-path-prefix=%USERPROFILE%=user"
call npx --no-install tauri build || exit /b 1
if not exist "release\" mkdir release
copy /y "src-tauri\target\release\bundle\nsis\*-setup.exe" "release\" >nul || exit /b 1
call "%~dp0StellarLight Clean.bat"
echo Installer is in release\
