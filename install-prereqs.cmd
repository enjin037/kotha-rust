@echo off
setlocal
echo Installing Rust / Tauri v2 + Vulkan + CMake prerequisites via winget...
echo (Note: Visual Studio Build Tools may prompt for Administrator approval.)
echo.

echo [1/4] Installing Rustup (rustc + cargo)...
winget install --id Rustlang.Rustup -e --accept-package-agreements --accept-source-agreements

echo [2/4] Installing CMake...
winget install --id Kitware.CMake -e --accept-package-agreements --accept-source-agreements

echo [3/4] Installing Vulkan SDK...
winget install --id KhronosGroup.VulkanSDK -e --accept-package-agreements --accept-source-agreements

echo [4/5] Installing LLVM (libclang for whisper-rs bindgen)...
winget install --id LLVM.LLVM -e --accept-package-agreements --accept-source-agreements

echo [5/5] Installing Visual Studio 2022 C++ Build Tools (VCTools workload)...
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-package-agreements --accept-source-agreements --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

echo.
echo Done! Restart your terminal / Antigravity so PATH and VULKAN_SDK refresh.
pause
endlocal
