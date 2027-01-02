@echo off
cd /d "%~dp0"
title OpenMagic Stack, game server for your home network
echo.
echo   OpenMagic Stack, game server for your home network
rem Windows may let a second server run on the same port, and then it is not clear who reaches which one.
curl.exe --silent --max-time 2 --output nul http://127.0.0.1:7777/health && goto running
echo   On this computer: http://localhost:7777
echo   For the others: http://THE-ADDRESS-BELOW:7777
echo.
ipconfig | findstr /c:"IPv4"
echo.
echo   Everybody in your network can reach it. Windows may ask once to allow that.
echo   Close this window to stop the server.
echo.
start "" http://localhost:7777
online-server.exe --listen 0.0.0.0:7777 --web web
echo.
echo The server has stopped.
pause
goto :eof

:running
echo   A game server is already running on this computer. Close its window first, and then
echo   start this file again. Otherwise your friends would reach another server than you.
echo.
pause
