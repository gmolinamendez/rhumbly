@echo off
rem Windows smoke test of the CLI from cmd. Usage: smoke.cmd <path to rhumbly.exe>
setlocal EnableExtensions DisableDelayedExpansion
if not exist "%~f1" echo not found: "%~1"& exit /b 2
set "BINARY=%~f1"
rem By full path: another find.exe may come first on PATH.
set "FIND=%SystemRoot%\System32\find.exe"
set "BASE=%RUNNER_TEMP%"
if not defined BASE set "BASE=%TEMP%"
set "ROOT=%BASE%\rhumbly smoke cmd %RANDOM%%RANDOM%"
set "LOG=%ROOT%\output.log"
set "FAILED=0"

mkdir "%ROOT%\temp repo\src" || exit /b 1
pushd "%ROOT%\temp repo" || exit /b 1
git init -q || goto setup_failed
git config core.autocrlf true || goto setup_failed
>src\main.rs echo fn helper() -^> u32 { 1 }
>>src\main.rs echo fn main() { let _ = helper(); }
git add src/main.rs || goto setup_failed
git -c user.name=smoke -c user.email=smoke@example.invalid commit -q -m fixture || goto setup_failed
del src\main.rs || goto setup_failed
git checkout -q -- src/main.rs || goto setup_failed
rem Without CRLF on disk and a clean tree, the impact check would prove nothing.
git ls-files --eol src/main.rs >"%LOG%" || goto setup_failed
"%FIND%" "i/lf" "%LOG%" >nul || goto setup_failed
"%FIND%" "w/crlf" "%LOG%" >nul || goto setup_failed
git status --porcelain >"%LOG%" || goto setup_failed
for %%F in ("%LOG%") do if not "%%~zF"=="0" goto setup_failed

rem EXPECT is quoted for find.exe, which doubles quotes inside the text.
set EXPECT="init:"
call :check init init
set EXPECT="generation 1"
call :check index index
set EXPECT="function helper"
call :check symbol symbol helper
set EXPECT="main:"
call :check callers callers helper
set EXPECT="src/main.rs:"
call :check search search helper
set EXPECT="function helper"
call :check context context "change helper"
set EXPECT="status: fresh"
call :check status status
set EXPECT="""changed_files"": []"
call :check impact-clean-checkout --format json impact --base HEAD
set EXPECT="rhumbly.ast.v1"
call :check ast-backslash-path ast src\main.rs
set EXPECT="Usage:"
call :check help help

call :cleanup
if "%FAILED%"=="0" exit /b 0
echo %FAILED% check(s) failed
exit /b 1

:setup_failed
echo fixture setup failed
call :cleanup
exit /b 1

:cleanup
popd
rmdir /s /q "%ROOT%"
exit /b 0

rem check <name> <rhumbly arguments...>
:check
"%BINARY%" %2 %3 %4 %5 %6 %7 %8 %9 >"%LOG%" 2>&1
set "CODE=%ERRORLEVEL%"
set "PROBLEMS="
if not "%CODE%"=="0" set "PROBLEMS= [exit code %CODE%]"
"%FIND%" %EXPECT% "%LOG%" >nul || set "PROBLEMS=%PROBLEMS% [expected output missing]"
"%FIND%" "\\?\" "%LOG%" >nul && set "PROBLEMS=%PROBLEMS% [output contains a verbatim path prefix]"
if defined PROBLEMS goto check_failed
echo PASS %1
exit /b 0

:check_failed
set /a FAILED+=1
echo FAIL %1:%PROBLEMS%
type "%LOG%"
exit /b 0
