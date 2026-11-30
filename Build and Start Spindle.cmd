@echo off
setlocal
rem Build the latest Spindle source, then open it in this folder's workspace.
rem   "Build and Start Spindle.cmd"        build and start
rem   "Build and Start Spindle.cmd" test   run the tests first and stop if any fail
rem First it brings in new work: it fast-forwards main to origin/main and to the
rem incoming branch below, tags the version from Cargo.toml and pushes both. It never
rem merges anything that isn't a fast-forward, and a failed update doesn't stop the build.

rem Run from a temporary copy, so an update can replace this file safely.
if not "%SPINDLE_BUILD_FROM_TEMP%"=="1" (
    copy /y "%~f0" "%TEMP%\spindle-build-and-start.cmd" >nul
    set "SPINDLE_BUILD_FROM_TEMP=1"
    set "SPINDLE_HOME=%~dp0"
    "%TEMP%\spindle-build-and-start.cmd" %*
    exit /b
)
cd /d "%SPINDLE_HOME%"
call :update
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul
if errorlevel 1 (
    echo Rust is not installed or cargo is not on PATH. Install it from https://rustup.rs
    pause
    exit /b 1
)

rem Windows locks a running exe, so build into whichever output folder is not in use.
set "TARGET=target\staged"
powershell.exe -NoProfile -Command "if (Get-Process spindle -ErrorAction SilentlyContinue | Where-Object { $_.Path -like '*\target\staged\*' }) { exit 1 } else { exit 0 }"
if errorlevel 1 set "TARGET=target"

if /i "%~1"=="test" (
    echo Running tests...
    cargo test --release --locked --offline --target-dir "%TARGET%"
    if errorlevel 1 (
        echo.
        echo Tests failed. Spindle was not rebuilt.
        pause
        exit /b 1
    )
)

echo Building Spindle into %TARGET%...
cargo build --release --locked --offline --target-dir "%TARGET%"
if errorlevel 1 (
    echo Offline build failed. Retrying with network access for missing packages...
    cargo build --release --locked --target-dir "%TARGET%"
    if errorlevel 1 (
        echo.
        echo Build failed. The errors above show what to fix.
        pause
        exit /b 1
    )
)

rem One Spindle owns a workspace at a time. Offer to close the running copy.
powershell.exe -NoProfile -Command "if (Get-Process spindle -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }"
if errorlevel 1 (
    choice /c YN /m "Spindle is running. Close it and open the new build"
    if errorlevel 2 (
        echo The new build is ready. Close Spindle and run Start Spindle.cmd to use it.
        pause
        exit /b 0
    )
    powershell.exe -NoProfile -Command "$p = Get-Process spindle -ErrorAction SilentlyContinue; $p | ForEach-Object { [void]$_.CloseMainWindow() }; $p | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue; if (Get-Process spindle -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }"
    if errorlevel 1 (
        rem With background mode on, closing the window only hides Spindle to the tray.
        echo Spindle is still running, probably in the background from its tray icon.
        choice /c YN /m "Force it to close? Anything it is in the middle of stops"
        if errorlevel 2 (
            echo Close Spindle from its tray icon, then run Start Spindle.cmd.
            pause
            exit /b 1
        )
        powershell.exe -NoProfile -Command "Get-Process spindle -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 800; if (Get-Process spindle -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }"
        if errorlevel 1 (
            echo Spindle could not be closed. End it in Task Manager, then run Start Spindle.cmd.
            pause
            exit /b 1
        )
    )
)

powershell.exe -NoProfile -Command "$build = Get-Item -LiteralPath '.\target\release\spindle.exe','.\target\staged\release\spindle.exe' -ErrorAction SilentlyContinue | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1; Start-Process -FilePath $build.FullName -WorkingDirectory (Get-Location).Path"
exit /b 0

rem ---------------------------------------------------------------------------
:update
set "INCOMING=claude/cleanup-pass"
set "VERSION="
where git >nul 2>nul || (echo git was not found, so the update was skipped.& exit /b 0)
echo Checking GitHub for new work...
git fetch --quiet origin
if errorlevel 1 (echo Couldn't reach GitHub; building what's here.& exit /b 0)
for %%B in (main %INCOMING%) do call :forward origin/%%B
for /f "tokens=2 delims== " %%V in ('findstr /b /c:"version = " Cargo.toml') do if not defined VERSION set "VERSION=%%~V"
if not defined VERSION exit /b 0
git rev-parse -q --verify "refs/tags/v%VERSION%" >nul || git tag "v%VERSION%"
git push --quiet origin main "v%VERSION%"
if errorlevel 1 (echo Couldn't push main and v%VERSION% to GitHub; building anyway.) else (echo On GitHub: main and v%VERSION%.)
exit /b 0

:forward
git rev-parse -q --verify "%~1" >nul || exit /b 0
git merge-base --is-ancestor HEAD "%~1" || exit /b 0
for /f %%H in ('git rev-parse HEAD') do set "HERE=%%H"
for /f %%H in ('git rev-parse "%~1"') do if "%%H"=="%HERE%" exit /b 0
rem This script may already be the incoming version; let the update bring it in.
git checkout -- "Build and Start Spindle.cmd" 2>nul
git merge --ff-only --quiet "%~1"
if errorlevel 1 (echo Couldn't fast-forward to %~1; local changes are in the way.) else (echo Updated to %~1.)
exit /b 0
