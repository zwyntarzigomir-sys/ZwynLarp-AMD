@echo off
start "" /min powershell -NoProfile -ExecutionPolicy RemoteSigned -STA -File "%~dp0bin\launcher.ps1"
