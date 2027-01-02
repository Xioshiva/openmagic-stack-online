@echo off
cd /d "%~dp0"
title OpenMagic Stack, game server for your home network
echo.
echo   OpenMagic Stack, game server for your home network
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
