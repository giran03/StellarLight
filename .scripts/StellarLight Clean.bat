@echo off
setlocal EnableExtensions
cd /d "%~dp0.."
title StellarLight - Clean
if exist "src-tauri\target\debug\" rd /s /q "src-tauri\target\debug"
if exist "src-tauri\target\release\incremental\" rd /s /q "src-tauri\target\release\incremental"
