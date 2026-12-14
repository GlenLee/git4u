@echo off
setlocal
cd /d "%~dp0.."

rem node/pnpm come from fnm, which is not on PATH in a double-clicked cmd
where pnpm >nul 2>&1 || for /f "delims=" %%L in ('fnm env --shell cmd 2^>nul') do call %%L
where pnpm >nul 2>&1 || (echo [release] pnpm not found - run "fnm use default" first & goto fail)

if not exist "app\node_modules" (
    echo [release] installing dependencies...
    call pnpm --dir app install || goto fail
)

echo [release] building installers...
call pnpm --dir app tauri build || goto fail

if not exist "release" mkdir "release"
copy /y "rust\target\release\git4u-desktop.exe" "release\Git4U.exe" >nul
for /r "rust\target\release\bundle" %%f in (*.msi *.exe) do copy /y "%%f" "release\" >nul

echo.
echo [release] installers copied to "%cd%\release"
dir /b "release"
echo.
pause
exit /b 0

:fail
echo [release] build failed
pause
exit /b 1
