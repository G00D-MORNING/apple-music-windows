@echo off
rem Double-click to install Apple Music for Windows (no admin rights needed).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Install.ps1"
if errorlevel 1 pause
