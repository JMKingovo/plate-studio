@echo off
chcp 936 >nul
setlocal EnableExtensions
title Plate Studio - 一键打包

pushd "%~dp0" >nul
if errorlevel 1 (
  echo [错误] 无法进入脚本所在目录: %~dp0
  goto :fail
)

echo ============================================
echo  Plate Studio 一键打包（调用 scripts\package-windows.sh）
echo  工作目录: %CD%
echo ============================================
echo.

rem 双击启动时若未加载 cargo 用户环境，这里补上 PATH
if exist "%USERPROFILE%\.cargo\bin" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
if defined CARGO_HOME if exist "%CARGO_HOME%\bin" set "PATH=%CARGO_HOME%\bin;%PATH%"

set "PF86=%ProgramFiles(x86)%"
set "BASH="
if exist "%ProgramFiles%\Git\bin\bash.exe" set "BASH=%ProgramFiles%\Git\bin\bash.exe"
if not defined BASH if defined PF86 if exist "%PF86%\Git\bin\bash.exe" set "BASH=%PF86%\Git\bin\bash.exe"
if not defined BASH if exist "%LocalAppData%\Programs\Git\bin\bash.exe" set "BASH=%LocalAppData%\Programs\Git\bin\bash.exe"
if not defined BASH if exist "%ProgramFiles%\Git\usr\bin\bash.exe" set "BASH=%ProgramFiles%\Git\usr\bin\bash.exe"
if not defined BASH if defined PF86 if exist "%PF86%\Git\usr\bin\bash.exe" set "BASH=%PF86%\Git\usr\bin\bash.exe"
if not defined BASH if exist "%LocalAppData%\Programs\Git\usr\bin\bash.exe" set "BASH=%LocalAppData%\Programs\Git\usr\bin\bash.exe"
if not defined BASH (
  for /f "delims=" %%G in ('where git 2^>nul') do (
    if not defined BASH (
      for %%R in ("%%~dpG..") do (
        if not defined BASH if exist "%%~fR\bin\bash.exe" set "BASH=%%~fR\bin\bash.exe"
        if not defined BASH if exist "%%~fR\usr\bin\bash.exe" set "BASH=%%~fR\usr\bin\bash.exe"
      )
    )
  )
)

if not defined BASH (
  echo [错误] 找不到 Git Bash（bash.exe）。
  echo 请安装 Git for Windows 后重试。
  goto :fail
)

echo [1/2] 使用 Git Bash: %BASH%
echo [2/2] 执行 scripts\package-windows.sh ...
echo.

chcp 65001 >nul
"%BASH%" "scripts/package-windows.sh"
set "EXITCODE=%ERRORLEVEL%"
chcp 936 >nul

echo.
if not "%EXITCODE%"=="0" (
  echo [失败] 打包退出码: %EXITCODE%
  echo 请查看上方错误信息（常见原因: cargo 未安装、zip/unzip 不在 PATH、编译失败）。
  goto :done
)

echo [完成] 已生成:
echo   %CD%\plate-studio-windows.zip
echo   %CD%\plate-studio-skills.zip
goto :done

:fail
set "EXITCODE=1"
echo.

:done
echo.
echo 按任意键关闭窗口...
pause >nul
popd
endlocal & exit /b %EXITCODE%
