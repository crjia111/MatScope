@echo off
setlocal

cd /d "%~dp0"
if errorlevel 1 goto failed

rem Keep nested pnpm commands on the version pinned in package.json.
set "MATSCOPE_SHIM_DIR=%TEMP%\matscope-corepack-shims"
if not exist "%MATSCOPE_SHIM_DIR%" mkdir "%MATSCOPE_SHIM_DIR%"
call corepack enable pnpm --install-directory "%MATSCOPE_SHIM_DIR%"
if errorlevel 1 goto failed
set "PATH=%MATSCOPE_SHIM_DIR%;%PATH%"

call corepack pnpm dev:web
if errorlevel 1 goto failed
exit /b 0

:failed
echo.
echo MatScope web service failed to start. See the error above.
pause
exit /b 1
