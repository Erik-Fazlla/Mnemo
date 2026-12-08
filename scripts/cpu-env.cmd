@echo off
rem Environment for the CPU-only build: whisper.cpp compiled with clang-cl through Ninja.
rem MSVC-compiled ggml ran ~30x slower than real time on an i5-9400F; clang-cl is the
rem compiler whisper.cpp recommends on Windows.
set "VSROOT=C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools"
call "%VSROOT%\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set "PATH=%VSROOT%\VC\Tools\Llvm\x64\bin;%VSROOT%\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja;%VSROOT%\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin;%USERPROFILE%\.cargo\bin;%PATH%"
set CMAKE_GENERATOR=Ninja
set CC=clang-cl
set CXX=clang-cl
set CARGO_TARGET_DIR=%~dp0..\target-cpu
rem libopus's SSE4.1 files need these flags; its CMake only adds them for gcc/clang, not
rem clang-cl. Every CPU that runs Windows 10/11 has SSSE3 and SSE4.1.
set "CFLAGS=-mssse3 -msse4.1"
