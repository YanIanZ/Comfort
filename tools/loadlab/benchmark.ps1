param(
    [ValidateRange(1,16)] [int]$Clients = 8,
    [ValidateRange(1,86400)] [int]$Seconds = 10,
    [string]$OutputDirectory,
    [switch]$Sync
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
foreach ($tool in 'git','cargo','python') {
    Get-Command $tool -ErrorAction Stop | Out-Null
}
if (!$OutputDirectory) { $OutputDirectory = Join-Path $root ("target/lab-" + (Get-Date -Format yyyyMMddHHmmss)) }
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
$checkout = $root
$temp = $null
function Invoke-LabCommand {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program exited with $LASTEXITCODE" }
}
try {
    if ($Sync) {
        Invoke-LabCommand git @('-C',$root,'fetch','origin','main')
        $temp = Join-Path ([IO.Path]::GetTempPath()) ("comfort-" + [guid]::NewGuid())
        Invoke-LabCommand git @('-C',$root,'worktree','add','--detach',$temp,'FETCH_HEAD')
        $checkout = $temp
    }
    Push-Location $checkout
    try {
        Invoke-LabCommand cargo @('build','--locked','--release','-p','comfort-loadlab','--bins')
        $meta = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
        $bin = Join-Path $meta.target_directory 'release'
        Invoke-LabCommand python @('tools/loadlab/lab.py',"$Clients","$Seconds",$OutputDirectory,'--bin-dir',$bin)
    } finally { Pop-Location }
} finally {
    if ($temp -and $checkout -eq $temp) {
        Invoke-LabCommand git @('-C',$root,'worktree','remove',$temp)
    }
}
