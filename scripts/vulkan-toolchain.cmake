# Workaround for Vulkan SDK 1.4.370.0 shaderc/spirv-opt RoundingModeRTE regression
# on a subset of ggml-vulkan shaders: fall back to -O0 only if -O fails.
set(Vulkan_GLSLC_EXECUTABLE "${CMAKE_CURRENT_LIST_DIR}/glslc-safe.cmd" CACHE FILEPATH "Safe glslc wrapper" FORCE)
