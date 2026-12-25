<#
.SYNOPSIS
  Compila o Transcritor inteiro e gera o instalador em dist\.
.DESCRIPTION
  Baixa o codigo dos motores (versoes fixas, conferidas por SHA-256), compila os dois motores em C++ e o
  aplicativo em Rust, monta dist\Transcritor e chama o Inno Setup. Requisitos no README.md.
.EXAMPLE
  .\compilar.ps1
.EXAMPLE
  .\compilar.ps1 -SoAplicativo      # recompila so o aplicativo e refaz o instalador
#>
param(
    # Pasta curta para os arquivos intermediarios: caminhos longos quebram a compilacao dos motores.
    [string]$Trabalho = "$env:SystemDrive\tc",
    [string]$VulkanSdk = $env:VULKAN_SDK,
    [string]$InnoSetup = "",
    [int]$Tarefas = [Math]::Max(1, [Environment]::ProcessorCount - 2),
    [switch]$SoAplicativo,
    [switch]$SemInstalador
)
$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = "Tls12"
$ProgressPreference = "SilentlyContinue"
$raiz = $PSScriptRoot

function Invoke-Programa([string]$exe, [string[]]$argumentos) {
    & $exe @argumentos
    if ($LASTEXITCODE -ne 0) { throw "Falhou ($LASTEXITCODE): $exe $argumentos" }
}

function Get-Arquivo([string]$url, [string]$destino, [string]$sha) {
    if (-not (Test-Path $destino) -or (Get-FileHash $destino).Hash -ne $sha) {
        Write-Host "Baixando $url"
        Invoke-WebRequest $url -OutFile $destino -UseBasicParsing
    }
    if ((Get-FileHash $destino).Hash -ne $sha) { throw "Arquivo diferente do esperado: $destino" }
}

# --- Ferramentas ---------------------------------------------------------------------------------
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) { throw "Instale o Visual Studio Build Tools 2022 com 'Desenvolvimento para desktop com C++'." }
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw "O Visual Studio Build Tools esta sem as ferramentas de C++." }
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw "Instale o Rust: https://rustup.rs" }
# Traz para esta janela as variaveis do compilador.
cmd /c "`"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul && set" | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') { Set-Item -Path "env:$($matches[1])" -Value $matches[2] }
}
$extra = "$vs\Common7\IDE\CommonExtensions\Microsoft\CMake"
$env:PATH = "$extra\CMake\bin;$extra\Ninja;$env:PATH"

New-Item -ItemType Directory -Force $Trabalho | Out-Null
$Trabalho = (Resolve-Path $Trabalho).Path
$t = $Trabalho -replace '\\', '/'
$fonte = $raiz -replace '\\', '/'

# --- Motores -------------------------------------------------------------------------------------
if (-not $SoAplicativo) {
    if (-not $VulkanSdk -or -not (Test-Path "$VulkanSdk\Bin\glslc.exe")) {
        throw "Instale o Vulkan SDK (https://vulkan.lunarg.com/sdk/home) ou informe -VulkanSdk."
    }
    $env:VULKAN_SDK = $VulkanSdk
    $env:PATH = "$VulkanSdk\Bin;$env:PATH"
    Get-Arquivo "https://github.com/handy-computer/transcribe.cpp/archive/refs/tags/v0.6.0.tar.gz" "$Trabalho\transcribe.tgz" `
        "ae169b69f2406878d61401c2779f7ba33e7de9328b6703362add4aabfcb28253"
    Get-Arquivo "https://github.com/ggml-org/llama.cpp/archive/refs/tags/v1.2.0.tar.gz" "$Trabalho\llama.tgz" `
        "37b7738ab4410424bc0534720c39b9cfd0157f2ee99f971b2428f512c386f895"
    foreach ($n in "transcribe", "llama") {
        Invoke-Programa "$env:SystemRoot\System32\tar.exe" @("-xzf", "$Trabalho\$n.tgz", "-C", $Trabalho)
    }
    Invoke-Programa cmake @("-G", "Ninja", "-S", "$fonte/motores/voz", "-B", "$t/voz", "-DCMAKE_BUILD_TYPE=Release",
        "-DTRANSCRIBE_FONTE=$t/transcribe.cpp-0.6.0")
    Invoke-Programa cmake @("--build", "$t/voz", "-j", "$Tarefas")
    Invoke-Programa cmake @("-G", "Ninja", "-S", "$fonte/motores/traducao", "-B", "$t/traducao", "-DCMAKE_BUILD_TYPE=Release",
        "-DLLAMA_FONTE=$t/llama.cpp-1.2.0")
    Invoke-Programa cmake @("--build", "$t/traducao", "-j", "$Tarefas")
}

# --- Aplicativo ----------------------------------------------------------------------------------
$env:CARGO_TARGET_DIR = "$Trabalho\app"
Push-Location "$raiz\app"
try {
    Invoke-Programa cargo @("test", "--locked", "-j", "$Tarefas")
    Invoke-Programa cargo @("build", "--release", "--locked", "-j", "$Tarefas")
} finally { Pop-Location }
Push-Location "$raiz\compartilhar"
try {
    Invoke-Programa cargo @("test", "--locked", "-j", "$Tarefas")
    Invoke-Programa cargo @("build", "--release", "--locked", "-j", "$Tarefas")
} finally { Pop-Location }
$versao = (Select-String -Path "$raiz\app\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

# --- Montagem ------------------------------------------------------------------------------------
$dist = "$raiz\dist\Transcritor"
if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
New-Item -ItemType Directory -Force "$dist\motores\voz", "$dist\motores\traducao\gpu", "$dist\licencas" | Out-Null
Copy-Item "$Trabalho\app\release\Transcritor.exe" $dist
Copy-Item "$Trabalho\voz\bin\motor-voz.exe", "$Trabalho\voz\bin\*.dll" "$dist\motores\voz"
Copy-Item "$Trabalho\traducao\bin\motor-traducao.exe", "$Trabalho\traducao\bin\*.dll" "$dist\motores\traducao"
Copy-Item "$Trabalho\traducao\bin\gpu\ggml-vulkan.dll" "$dist\motores\traducao\gpu"
# Bibliotecas do Visual C++ ao lado dos motores: nada a instalar no computador do usuario.
$crt = Get-ChildItem "$vs\VC\Redist\MSVC\14*\x64\Microsoft.VC143.CRT" | Sort-Object FullName | Select-Object -Last 1
foreach ($m in "voz", "traducao") {
    foreach ($d in "msvcp140", "vcruntime140", "vcruntime140_1") { Copy-Item "$crt\$d.dll" "$dist\motores\$m" }
}
# Detectores de fala e de idioma: pequenos, vao junto com o programa.
$hf = "https://huggingface.co/handy-computer"
Get-Arquivo "$hf/silero-vad-v6.2-gguf/resolve/a9b2d61c20ae4ddf3644edb34969e8185a485448/silero-vad-v6.2-F32.gguf" `
    "$Trabalho\fala.gguf" "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6"
Get-Arquivo "$hf/lang-id-voxlingua107-ecapa-gguf/resolve/e59f0f3847e77723b7d58447ef9456fa0c7e9436/lang-id-voxlingua107-ecapa-Q8_0.gguf" `
    "$Trabalho\idioma.gguf" "063e6cb0af3d53085fc7d68356dfde5ecee2ffa7bc79855f7e4ff930081bfe3a"
Copy-Item "$Trabalho\fala.gguf" "$dist\motores\voz\deteccao-de-fala.gguf"
Copy-Item "$Trabalho\idioma.gguf" "$dist\motores\voz\deteccao-de-idioma.gguf"
Copy-Item "$raiz\licencas\*" "$dist\licencas"
& "$raiz\ferramentas\pacote.ps1" -Executavel "$Trabalho\app\release\Compartilhar.exe" -Destino "$dist\compartilhar" `
    -Trabalho $Trabalho

# --- Instalador ----------------------------------------------------------------------------------
if (-not $SemInstalador) {
    if (-not $InnoSetup) {
        $InnoSetup = @("${env:ProgramFiles(x86)}\Inno Setup 6", "$env:LOCALAPPDATA\Programs\Inno Setup 6") |
            Where-Object { Test-Path "$_\ISCC.exe" } | Select-Object -First 1
    }
    if (-not $InnoSetup) { throw "Instale o Inno Setup 6.7 (winget install JRSoftware.InnoSetup) ou informe -InnoSetup." }
    Invoke-Programa "$InnoSetup\ISCC.exe" @("/Qp", "/DVersao=$versao", "/DOrigem=$dist", "/DSaida=$raiz\dist", "$raiz\instalador\transcritor.iss")
    Get-ChildItem "$raiz\dist\*.exe" | ForEach-Object { Write-Host ("Pronto: {0} ({1:N1} MB)" -f $_.FullName, ($_.Length / 1MB)) }
}
