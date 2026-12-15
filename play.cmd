@echo off
rem Brings the development build up to date, then starts it as a player would: the demo,
rem on its main menu.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\play.ps1"
