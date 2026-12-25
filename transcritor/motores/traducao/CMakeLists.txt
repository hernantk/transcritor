cmake_minimum_required(VERSION 3.21)
# Antes de project(): com o MSVC, o padrao seria Debug, dezenas de vezes mais lento.
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release CACHE STRING "" FORCE)
endif()
project(motor-traducao C CXX)
include(../comum/opcoes.cmake)
set(LLAMA_FONTE "" CACHE PATH "Pasta do codigo do llama.cpp")
set(GGML_VULKAN ON CACHE BOOL "" FORCE)
set(GGML_BACKEND_DL ON CACHE BOOL "" FORCE)
foreach(o COMMON TESTS TOOLS EXAMPLES SERVER APP)
  set(LLAMA_BUILD_${o} OFF CACHE BOOL "" FORCE)
endforeach()
add_subdirectory(${LLAMA_FONTE} llama)
add_executable(motor-traducao motor_traducao.cpp)
target_link_libraries(motor-traducao PRIVATE llama ggml)
target_link_options(motor-traducao PRIVATE /ENTRY:wmainCRTStartup /SUBSYSTEM:CONSOLE)
# O modulo da GPU fica separado: assim o modo CPU nunca carrega o driver de video.
set_target_properties(ggml-vulkan PROPERTIES
  RUNTIME_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/bin/gpu
  LIBRARY_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/bin/gpu)
