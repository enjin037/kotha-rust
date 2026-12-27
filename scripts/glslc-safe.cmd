@echo off
node "%~dp0glslc-safe.mjs" %*
exit /b %ERRORLEVEL%
