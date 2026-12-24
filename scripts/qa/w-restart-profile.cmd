@echo off
taskkill /F /IM chronos_app.exe >nul 2>&1
start "" "C:\Users\daniel\chronos-src\build\windows\x64\runner\Profile\chronos_app.exe"
