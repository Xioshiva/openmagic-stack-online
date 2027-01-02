@echo off
setlocal
cd /d "%~dp0"
title OpenMagic Stack, Discord bot
echo.
echo   OpenMagic Stack, Discord bot: whoever speaks on Discord moves their mouth in the game
echo.
if exist token.txt goto find
if exist token.txt.txt goto twice
echo   There is no file token.txt in this folder, so the bot cannot sign in to Discord.
echo   DISCORD.txt says how to make a bot and get its token. Then:
echo     1. Open Notepad, paste the token, and nothing else.
echo     2. Save it in this folder under the name token.txt.
echo     3. Start this file again.
echo   The token is a password. Show it to nobody.
goto end

:twice
echo   The file with the token is called token.txt.txt. Windows often hides the last ".txt".
echo   Rename it: take away one ".txt", and start this file again.
goto end

:find
rem The server for the internet is on port 7778, the others on 7777. Another port can be given to this file.
set "PORT=%~1"
if defined PORT goto run
curl.exe --silent --max-time 2 --output nul http://127.0.0.1:7777/health && set "PORT=7777"
curl.exe --silent --max-time 2 --output nul http://127.0.0.1:7778/health && set "PORT=7778"
if defined PORT goto run
set "PORT=7777"
echo   No game server is running on this computer yet. That is fine if your 3D table starts one
echo   when you click "Host a game". Otherwise start the server now.
echo   The bot looks for it when you type /listen.
goto start

:run
echo   It uses the game server on port %PORT% of this computer.

:start
echo   In Discord, join the voice channel and type /listen. DISCORD.txt says the rest.
echo   Close this window to stop the bot.
echo.
online-discord.exe --server 127.0.0.1:%PORT% --token-file token.txt
echo.
echo   The bot has stopped.

:end
echo.
pause
