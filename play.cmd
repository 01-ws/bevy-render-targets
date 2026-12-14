@echo off
rem Brings the development build up to date, then starts it as a player would: the launcher,
rem then the demo's main menu.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\play.ps1"
