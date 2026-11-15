# Mesure l'explorateur sur un dossier (jalon 16), sans fenêtre visible :
# lance l'application cachée avec la trace, attend, puis donne le temps CPU de
# l'application et des processus de vignettes de Windows (dllhost) pendant
# l'essai, et le nombre de vignettes faites. Rien n'est capturé à l'écran.
#
#   powershell -File tools\mesure-explorateur.ps1 -Exe target\release\indexfiles-app.exe -Dossier D:\Basics -Donnees <dossier temporaire> [-Secondes 25] [-Defile] [-Vue large|small|compact|list]
#
# Le dossier de données doit être temporaire (INDEXFILES_DATA_DIR) ; il est vidé
# avant l'essai (vignettes froides), sauf avec -GarderCache. Attendre une minute
# entre deux essais (processus WebView2 orphelin, voir CLAUDE.md).
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Dossier,
    [Parameter(Mandatory = $true)][string]$Donnees,
    [int]$Secondes = 25,
    [switch]$Defile,
    # Jalon 17 : la vue imposée (sinon celle enregistrée par l'application
    # installée, dont le profil WebView2 est partagé : souvent la liste).
    [ValidateSet("large", "small", "compact", "list")][string]$Vue = "large",
    [switch]$GarderCache
)
if (-not $GarderCache) { Remove-Item -Recurse -Force $Donnees -ErrorAction SilentlyContinue }
New-Item -ItemType Directory -Force $Donnees | Out-Null
$env:INDEXFILES_DATA_DIR = $Donnees
$env:INDEXFILES_TRACE = "1"
$env:INDEXFILES_PERF = if ($Defile) { "defile,vue=$Vue" } else { "vue=$Vue" }
$trace = Join-Path $Donnees "trace.txt"
$hotes = @{}
Get-Process dllhost -ErrorAction SilentlyContinue | ForEach-Object { $hotes[$_.Id] = $_.TotalProcessorTime.TotalSeconds }
$p = Start-Process -FilePath $Exe -ArgumentList '--hidden', '--explorer', $Dossier -RedirectStandardError $trace -RedirectStandardOutput (Join-Path $Donnees "sortie.txt") -PassThru
Start-Sleep -Seconds $Secondes
$p.Refresh()
$cpuApp = $p.TotalProcessorTime.TotalSeconds
$memApp = [int]($p.PeakWorkingSet64 / 1MB)
$memFin = [int]($p.WorkingSet64 / 1MB)
$prive = [int]($p.PrivateMemorySize64 / 1MB)
$cpuHotes = 0
Get-Process dllhost -ErrorAction SilentlyContinue | ForEach-Object {
    $avant = if ($hotes.ContainsKey($_.Id)) { $hotes[$_.Id] } else { 0 }
    $cpuHotes += $_.TotalProcessorTime.TotalSeconds - $avant
}
# Jalon 17 : les processus WebView2 de l'application (descendants de son
# processus : navigateur, rendu de la page, GPU, utilitaires), qui décodent les
# images et dessinent ; jusque-là non comptés.
$tous = Get-CimInstance Win32_Process
$famille = @{ [uint32]$p.Id = $true }
do {
    $avant = $famille.Count
    foreach ($x in $tous) { if ($famille.ContainsKey([uint32]$x.ParentProcessId)) { $famille[[uint32]$x.ProcessId] = $true } }
} while ($famille.Count -gt $avant)
$cpuWeb = 0; $memWeb = 0
foreach ($id in $famille.Keys) {
    if ($id -eq $p.Id) { continue }
    $w = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($w) { $cpuWeb += $w.TotalProcessorTime.TotalSeconds; $memWeb += $w.PrivateMemorySize64 }
}
$memWeb = [int]($memWeb / 1MB)
Stop-Process -Id $p.Id -Force
$lignes = Get-Content $trace -Encoding UTF8
$images = 0
foreach ($l in $lignes) { if ($l -match 'explorer_thumbnails .* (\d+) image\(s\)') { $images += [int]$matches[1] } }
"CPU application : {0:N1} s ; CPU WebView2 : {7:N1} s ; CPU dllhost : {1:N1} s ; mémoire application : pointe {2} Mo, à la fin {5} Mo (privée {6} Mo) ; WebView2 privée {8} Mo ; vignettes : {3} en {4} s" -f $cpuApp, $cpuHotes, $memApp, $images, $Secondes, $memFin, $prive, $cpuWeb, $memWeb
# Jalon 17 : du dossier affiché à la dernière vignette reçue (sans -Defile :
# celles du premier écran), la mesure à faire baisser.
$affiche = $null; $derniere = $null
foreach ($l in $lignes) {
    if ($l -match '^\[indexfiles \+(\d+) ms\] (.*)$') {
        $t = [int]$matches[1]; $quoi = $matches[2]
        if ($null -eq $affiche -and $quoi -match '^ui : dossier ') { $affiche = $t }
        if ($quoi -match '^explorer_thumbnails ') { $derniere = $t }
    }
}
if ($null -ne $affiche -and $null -ne $derniere) { "Dossier affiché à +{0} ms ; dernière vignette {1} ms après" -f $affiche, ($derniere - $affiche) }
$lignes | Where-Object { $_ -match 'ui :' }
