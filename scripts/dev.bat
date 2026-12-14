@echo off
setlocal
cd /d "%~dp0.."

rem node/pnpm come from fnm, which is not on PATH in a double-clicked cmd
where pnpm >nul 2>&1 || for /f "delims=" %%L in ('fnm env --shell cmd 2^>nul') do call %%L
where pnpm >nul 2>&1 || (echo [dev] pnpm not found - run "fnm use default" first & goto fail)

if not exist "app\node_modules" (
    echo [dev] installing dependencies...
    call pnpm --dir app install || goto fail
)

echo [dev] starting tauri dev...
call pnpm --dir app tauri dev
goto :eof

:fail
echo [dev] failed
exit /b 1
