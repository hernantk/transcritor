<#
.SYNOPSIS
  Monta o pacote que poe o Transcritor no Compartilhar do Windows 11. Chamado por compilar.ps1.
#>
param(
    [Parameter(Mandatory)][string]$Executavel,
    [Parameter(Mandatory)][string]$Destino,
    [Parameter(Mandatory)][string]$Trabalho
)
$ErrorActionPreference = "Stop"
$raiz = Split-Path $PSScriptRoot
$sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" -ErrorAction SilentlyContinue |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $sdk) { throw "Falta o Windows SDK (makeappx.exe). Ele vem com o Visual Studio Build Tools." }

$monta = "$Trabalho\pacote"
if (Test-Path $monta) { Remove-Item -Recurse -Force $monta }
New-Item -ItemType Directory -Force $monta, $Destino | Out-Null
Copy-Item "$raiz\compartilhar\pacote.xml" "$monta\AppxManifest.xml"

Add-Type -AssemblyName System.Drawing
$icone = [Drawing.Image]::FromFile("$raiz\app\recursos\icone.png")
try {
    foreach ($n in 44, 150) {
        $b = New-Object Drawing.Bitmap $n, $n
        $g = [Drawing.Graphics]::FromImage($b)
        $g.InterpolationMode = "HighQualityBicubic"; $g.PixelOffsetMode = "HighQuality"
        $g.DrawImage($icone, 0, 0, $n, $n)
        $g.Dispose(); $b.Save("$monta\logo$n.png", [Drawing.Imaging.ImageFormat]::Png); $b.Dispose()
    }
} finally { $icone.Dispose() }

$msix = "$Destino\Compartilhar.msix"
& $sdk.FullName pack /o /nv /d $monta /p $msix | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makeappx falhou ($LASTEXITCODE)" }

Copy-Item $Executavel "$Destino\Compartilhar.exe"
Copy-Item "$monta\logo44.png", "$monta\logo150.png" $Destino
