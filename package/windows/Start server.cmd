@echo off
cd /d "%~dp0"
title OpenMagic Stack, game server
echo.
echo   OpenMagic Stack, game server
rem Windows may let a second server run on the same port, and then it is not clear who reaches which one.
curl.exe --silent --max-time 2 --output nul http://127.0.0.1:7777/health && goto running
echo   The game opens in your browser: http://localhost:7777
echo   Only this computer can reach it. Close this window to stop the server.
echo.
echo   Do you play with others in your home network? Then close this window, and open
echo   "Start server for my home network.cmd" instead.
echo.
start "" http://localhost:7777
online-server.exe --web web
echo.
echo The server has stopped.
pause
goto :eof

:running
echo   A game server is already running on this computer. Close its window first, and then
echo   start this file again. Otherwise your friends would reach another server than you.
echo.
pause
