@echo off
cd /d "%~dp0"
title OpenMagic Stack, game server
echo.
echo   OpenMagic Stack, game server
echo   The game opens in your browser: http://localhost:7777
echo   Only this computer can reach it. Close this window to stop the server.
echo.
start "" http://localhost:7777
online-server.exe --web web
echo.
echo The server has stopped.
pause
