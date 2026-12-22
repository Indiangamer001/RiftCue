@echo off
rem Build the Rust app, embed resources, and package portable ZIP + installer.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build.ps1" %*
exit /b %ERRORLEVEL%
