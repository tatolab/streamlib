# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
#
# install.ps1 against releases this test makes, served over plain http, for a
# user whose %LOCALAPPDATA% is a fresh folder. Needs Windows, python, and the C#
# compiler Windows carries; no administrator. It puts the person's own Path back
# as it was when it ends.
#
# A unit's programs are one stand-in: `--version` prints the name and version it
# is of, `enable-virtual-camera --remove` removes the camera's folder as the real
# one does, and without arguments it sleeps, so the process runs from its
# build's folder as a real runtime does.

param(
    # The PowerShell to run the installer in: `powershell` for the one Windows carries, `pwsh` for PowerShell 7.
    [string] $PowerShellToInstallWith = 'powershell'
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

$installerFolder = Split-Path -Parent $PSScriptRoot
$testFolder = Join-Path ([IO.Path]::GetTempPath()) "tatolab install $PID"
$releaseServerRoot = Join-Path $testFolder 'server'
$localApplicationData = Join-Path $testFolder 'local'
$installFolder = Join-Path $localApplicationData 'Programs\Tatolab'
$commandFolder = Join-Path $installFolder 'current\bin'
$releaseServerPort = 8732
$releaseServerBaseUrl = "http://127.0.0.1:$releaseServerPort"
$bundledVulkanIcdManifestInAUnit = 'lib\tatolab\lend\tatolab\runtime\_vulkan_driver\lvp_icd.x86_64.json'

function Assert-That([bool] $holds, [string] $otherwise) {
    if (-not $holds) { throw "FAIL: $otherwise" }
}

function Write-Pass([string] $words) {
    Write-Host "ok - $words"
}

# The 40-hex streamlib commit a test names by `$name`.
function Get-CommitNamed([string] $name) {
    $sha1 = [Security.Cryptography.SHA1]::Create()
    try { return -join ($sha1.ComputeHash([Text.Encoding]::UTF8.GetBytes($name)) | ForEach-Object { $_.ToString('x2') }) } finally { $sha1.Dispose() }
}

function Get-BuildOf([string] $version, [string] $commit) {
    return "$version-$($commit.Substring(0, 12))"
}

function New-StandInProgram([string] $program) {
    $source = Join-Path $testFolder 'stand_in_program.cs'
    [IO.File]::WriteAllText($source, @'
using System;
using System.IO;
using System.Threading;
static class StandInProgram {
    static int Main(string[] arguments) {
        string program = System.Reflection.Assembly.GetExecutingAssembly().Location;
        string version = File.ReadAllText(Path.Combine(Path.GetDirectoryName(program), "..\\stand-in-version")).Trim();
        Console.WriteLine(Path.GetFileNameWithoutExtension(program) + " " + version);
        if (arguments.Length == 0) Thread.Sleep(Timeout.Infinite);
        if (string.Join(" ", arguments) == "enable-virtual-camera --remove") return RemoveTheCamera();
        return 0;
    }
    static int RemoveTheCamera() {
        string cameras = Path.Combine(Environment.GetEnvironmentVariable("LOCALAPPDATA"), "Tatolab\\virtual-camera");
        if (File.Exists(Path.Combine(cameras, "refused"))) { Console.Error.WriteLine("the registry refused a change"); return 1; }
        if (Directory.Exists(cameras) && !File.Exists(Path.Combine(cameras, "open-in-a-program"))) Directory.Delete(cameras, true);
        Console.WriteLine("Tato Studio Camera is removed.");
        return 0;
    }
}
'@)
    $compiler = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    & $compiler /nologo "/out:$program" $source
    Assert-That ($LASTEXITCODE -eq 0) 'the stand-in program did not compile'
}

# A release of `$version` from `$commit`, without the member `$leftOut` when it is named.
function New-Release([string] $version, [string] $commit, [string] $leftOut = '') {
    $unit = Join-Path $testFolder "unit-$version"
    New-Item -ItemType Directory -Path (Join-Path $unit 'bin'), (Split-Path -Parent (Join-Path $unit $bundledVulkanIcdManifestInAUnit)) -Force | Out-Null
    foreach ($program in 'tatolabd', 'tatolab', 'uv') { Copy-Item $standInProgram (Join-Path $unit "bin\$program.exe") }
    [IO.File]::WriteAllText((Join-Path $unit $bundledVulkanIcdManifestInAUnit), '{}')
    [IO.File]::WriteAllText((Join-Path $unit 'stand-in-version'), $version)
    [IO.File]::WriteAllText((Join-Path $unit 'streamlib-commit'), "$commit`n")
    if ($leftOut) { Remove-Item -LiteralPath (Join-Path $unit $leftOut) }
    $releaseFolder = Join-Path $releaseServerRoot "releases\$version"
    New-Item -ItemType Directory -Path $releaseFolder -Force | Out-Null
    $archiveName = "tatolab-runtime-$version-x86_64-windows.tar.gz"
    & (Join-Path $env:SystemRoot 'System32\tar.exe') -czf (Join-Path $releaseFolder $archiveName) -C $unit .
    Assert-That ($LASTEXITCODE -eq 0) "the release $version could not be packed"
    $sha256 = (Get-FileHash -LiteralPath (Join-Path $releaseFolder $archiveName) -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText((Join-Path $releaseFolder "$archiveName.sha256"), "$sha256  $archiveName`n")
    Remove-Item -LiteralPath $unit -Recurse -Force
}

function Publish-On([string] $channelPointer, [string] $version) {
    [IO.File]::WriteAllText((Join-Path $releaseServerRoot $channelPointer), "$version`n")
}

# Runs the installer as a person does, answering its words and whether it succeeded.
function Invoke-Installer([string] $arguments = '') {
    $command = "irm $releaseServerBaseUrl/install.ps1 | iex"
    if ($arguments) { $command = "& ([scriptblock]::Create((irm $releaseServerBaseUrl/install.ps1))) $arguments" }
    # A refusal's own words, which PowerShell would otherwise break to the console's width.
    $command = "try { $command } catch { [Console]::Error.WriteLine(`$_.Exception.Message); exit 1 }"
    # Windows PowerShell makes a refusal's words, on standard error, an error of this session's.
    $ErrorActionPreference = 'Continue'
    $output = & $PowerShellToInstallWith -NoProfile -NonInteractive -Command $command 2>&1 | Out-String
    $succeeded = $LASTEXITCODE -eq 0
    return [pscustomobject] @{ Succeeded = $succeeded; Output = $output; Words = $output -replace '\s+', ' ' }
}

function Get-CurrentBuild {
    $junction = Get-Item -LiteralPath (Join-Path $installFolder 'current') -Force -ErrorAction SilentlyContinue
    if ($null -eq $junction) { return '' }
    Assert-That ($junction.LinkType -eq 'Junction') 'current is not a junction'
    return Split-Path -Leaf @($junction.Target)[0]
}

function Test-BuildIsInstalled([string] $build) {
    return Test-Path -LiteralPath (Join-Path $installFolder "$build\bin\tatolabd.exe")
}

function Get-PersonsPath {
    $environmentKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    try { return [string] $environmentKey.GetValue('Path', '', 'DoNotExpandEnvironmentNames') } finally { $environmentKey.Dispose() }
}

function Get-KindOfThePersonsPath {
    $environmentKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    try {
        if ($environmentKey.GetValueNames() -notcontains 'Path') { return 'ExpandString' }
        return $environmentKey.GetValueKind('Path')
    } finally { $environmentKey.Dispose() }
}

function Set-PersonsPath([string] $path, $kind = 'ExpandString') {
    $environmentKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try { $environmentKey.SetValue('Path', $path, $kind) } finally { $environmentKey.Dispose() }
}

New-Item -ItemType Directory -Path $releaseServerRoot, $localApplicationData | Out-Null
$pathBeforeTheTest = Get-PersonsPath
$kindOfThePathBeforeTheTest = Get-KindOfThePersonsPath
$localApplicationDataBeforeTheTest = $env:LOCALAPPDATA
$releaseServer = $null
$standInRuntime = $null
try {
    $standInProgram = Join-Path $testFolder 'stand-in-program.exe'
    New-StandInProgram $standInProgram
    Copy-Item (Join-Path $installerFolder 'install.ps1') $releaseServerRoot
    $releaseServer = Start-Process python -ArgumentList '-m', 'http.server', $releaseServerPort, '--bind', '127.0.0.1', '--directory', "`"$releaseServerRoot`"" -PassThru -WindowStyle Hidden
    for ($attempt = 1; ; $attempt++) {
        try { Invoke-WebRequest "$releaseServerBaseUrl/install.ps1" -UseBasicParsing | Out-Null; break } catch {
            Assert-That ($attempt -lt 50) "the test's release server never answered on $releaseServerBaseUrl"
            Start-Sleep -Milliseconds 200
        }
    }
    $env:TATOLAB_INSTALL_BASE_URL = $releaseServerBaseUrl
    $env:LOCALAPPDATA = $localApplicationData
    $pathOfTheTest = '%USERPROFILE%\tools;C:\elsewhere'
    Set-PersonsPath $pathOfTheTest

    # --- a first install ---
    $commitA = Get-CommitNamed 'a'
    $buildA = Get-BuildOf '1.0.0' $commitA
    New-Release '1.0.0' $commitA
    Publish-On 'latest-windows' '1.0.0'
    $installed = Invoke-Installer
    Assert-That $installed.Succeeded "the first install failed: $($installed.Output)"
    Assert-That ((Get-CurrentBuild) -eq $buildA) "current does not stand for $buildA"
    Assert-That ("$(& (Join-Path $commandFolder 'tatolab.exe') --version)" -eq 'tatolab 1.0.0') "current's tatolab is not the release's"
    Assert-That ((Get-PersonsPath) -ceq "$pathOfTheTest;$commandFolder") "the Path is not the person's own with the command's folder last: $(Get-PersonsPath)"
    Assert-That ($installed.Words -like '*Start the runtime in a terminal of its own with: tatolabd*') "the installer did not say how to start the runtime: $($installed.Output)"
    Assert-That (-not (Get-Process tatolabd -ErrorAction SilentlyContinue | Where-Object { "$($_.Path)".StartsWith($installFolder) })) 'install.ps1 started a runtime'
    Write-Pass 'a first install unpacks the release into its build''s folder, puts it on the Path and starts nothing'

    # --- an upgrade under a running runtime keeps the build before ---
    $standInRuntime = Start-Process (Join-Path $commandFolder 'tatolabd.exe') -PassThru -WindowStyle Hidden
    Start-Sleep -Seconds 2
    Assert-That (-not $standInRuntime.HasExited) 'the stand-in runtime did not stay up'
    $commitB = Get-CommitNamed 'b'
    $buildB = Get-BuildOf '1.0.1' $commitB
    New-Release '1.0.1' $commitB
    Publish-On 'latest-windows' '1.0.1'
    $upgraded = Invoke-Installer
    Assert-That $upgraded.Succeeded "the upgrade failed: $($upgraded.Output)"
    Assert-That ((Get-CurrentBuild) -eq $buildB) "current does not stand for $buildB after the upgrade"
    Assert-That (Test-BuildIsInstalled $buildA) 'the build before the upgrade was not kept'
    Assert-That (-not $standInRuntime.HasExited) 'the upgrade stopped the running runtime'
    Assert-That ($upgraded.Words -like "*A runtime is running Tatolab $buildA; it keeps that build until it is restarted*") "the installer did not say the running runtime keeps its build: $($upgraded.Output)"
    Assert-That ((Get-PersonsPath) -ceq "$pathOfTheTest;$commandFolder") "the upgrade changed the Path: $(Get-PersonsPath)"
    Write-Pass 'an upgrade leaves a running runtime alone, says it keeps its build, and keeps the build before'

    # --- a download that is not the release is refused ---
    New-Release '1.0.2' (Get-CommitNamed 'c')
    [IO.File]::WriteAllText((Join-Path $releaseServerRoot 'releases\1.0.2\tatolab-runtime-1.0.2-x86_64-windows.tar.gz.sha256'), ('0' * 64))
    New-Release '1.0.2-without-the-driver' (Get-CommitNamed 'driver') $bundledVulkanIcdManifestInAUnit
    New-Release '1.0.2-without-uv' (Get-CommitNamed 'uv') 'bin\uv.exe'
    New-Release '1.0.2-without-the-commit' (Get-CommitNamed 'commit') 'streamlib-commit'
    $wordsRefusingEachRelease = [ordered] @{
        '1.0.2' = 'does not match its published sha256'
        '1.0.2-without-the-driver' = 'lvp_icd.x86_64.json'
        '1.0.2-without-uv' = 'bin\uv.exe'
        '1.0.2-without-the-commit' = 'carries no streamlib-commit'
    }
    foreach ($version in $wordsRefusingEachRelease.Keys) {
        Publish-On 'latest-windows' $version
        $refused = Invoke-Installer
        Assert-That (-not $refused.Succeeded) "the release $version was installed"
        Assert-That $refused.Words.Contains($wordsRefusingEachRelease[$version]) "the refusal of $version does not say why: $($refused.Output)"
        Assert-That ((Get-CurrentBuild) -eq $buildB) "the refused release $version moved current"
        Assert-That (@(Get-ChildItem -LiteralPath $installFolder -Force | Where-Object { $_.Name -like '1.0.2*' -or $_.Name -like '.partial-*' }).Count -eq 0) "the refused release $version was left unpacked"
    }
    Write-Pass 'a release that does not match its sha256, or misses a member, is refused and changes nothing'

    # --- a build a program runs from is kept past the build before ---
    $commitD = Get-CommitNamed 'd'
    $buildD = Get-BuildOf '1.0.3' $commitD
    New-Release '1.0.3' $commitD
    Publish-On 'latest-windows' '1.0.3'
    $third = Invoke-Installer
    Assert-That $third.Succeeded "the third install failed: $($third.Output)"
    Assert-That ((Test-BuildIsInstalled $buildA) -and (Test-BuildIsInstalled $buildB)) 'a build in use, or the build before, was removed'
    Assert-That ($third.Words -like "*Keeping Tatolab $buildA, which tatolabd.exe still runs from*") "the installer did not say why it kept ${buildA}: $($third.Output)"
    Write-Pass 'a build a running runtime runs from is kept past the build before'

    # --- -Uninstall refuses under a running runtime ---
    $refusedUninstall = Invoke-Installer '-Uninstall'
    Assert-That (-not $refusedUninstall.Succeeded) '-Uninstall went ahead under a running runtime'
    Assert-That ($refusedUninstall.Words -like "*tatolabd.exe is running from Tatolab $buildA*stop it, then uninstall*") "the -Uninstall refusal does not name the running build: $($refusedUninstall.Output)"
    Assert-That ((Get-CurrentBuild) -eq $buildD) 'a refused -Uninstall removed files'
    Stop-Process -Id $standInRuntime.Id
    $standInRuntime.WaitForExit()
    $standInRuntime = $null
    Write-Pass '-Uninstall refuses while a runtime runs from an installed build, naming it'

    # --- a fourth build removes the ones before the last, and -Channel picks the version ---
    $commitE = Get-CommitNamed 'e'
    $buildE = Get-BuildOf '1.0.4' $commitE
    New-Release '1.0.4' $commitE
    Publish-On 'dev-windows' '1.0.4'
    $fileOfBuildB = Join-Path $installFolder "$buildB\$bundledVulkanIcdManifestInAUnit"
    $fileOfBuildBHeldOpen = [IO.File]::Open($fileOfBuildB, 'Open', 'Read', 'None')
    try { $fourth = Invoke-Installer '-Channel dev' } finally { $fileOfBuildBHeldOpen.Dispose() }
    Assert-That $fourth.Succeeded "-Channel dev failed: $($fourth.Output)"
    Assert-That ((Get-CurrentBuild) -eq $buildE) "-Channel dev did not install dev's 1.0.4"
    Assert-That (Test-BuildIsInstalled $buildD) 'the build before was not kept'
    Assert-That (-not (Test-Path -LiteralPath (Join-Path $installFolder $buildA))) 'the oldest build was not removed'
    Assert-That ((Test-BuildIsInstalled $buildB) -and (Test-Path -LiteralPath $fileOfBuildB)) 'a build with a file held open was removed in part'
    Assert-That ($fourth.Words -like "*Keeping Tatolab $buildB, whose files a program still has open*") "the installer did not say why it kept ${buildB}: $($fourth.Output)"
    $back = Invoke-Installer '-Channel stable'
    Assert-That ($back.Succeeded -and (Get-CurrentBuild) -eq $buildD) "-Channel stable did not install latest's 1.0.3: $($back.Output)"
    Assert-That (-not (Test-Path -LiteralPath (Join-Path $installFolder $buildB))) 'a build nothing holds open any more was not removed'
    $unknownChannel = Invoke-Installer '-Channel beta'
    Assert-That (-not $unknownChannel.Succeeded -and $unknownChannel.Words.Contains('no release channel named `beta`; the channels are dev, nightly and stable')) "an unknown channel was not refused by name: $($unknownChannel.Output)"
    Assert-That ((Get-CurrentBuild) -eq $buildD) 'a refused -Channel moved current'
    Write-Pass '-Channel installs the version its channel serves and refuses an unknown one, and older builds are removed'

    # --- an -Uninstall a program stops part way leaves an install the next release goes over ---
    $fileOfBuildE = Join-Path $installFolder "$buildE\$bundledVulkanIcdManifestInAUnit"
    $fileOfBuildEHeldOpen = [IO.File]::Open($fileOfBuildE, 'Open', 'Read', 'None')
    try { $stoppedUninstall = Invoke-Installer '-Uninstall' } finally { $fileOfBuildEHeldOpen.Dispose() }
    Assert-That (-not $stoppedUninstall.Succeeded) '-Uninstall went ahead with a file of a build held open'
    Assert-That ($stoppedUninstall.Words -like "*a program still has files of Tatolab $buildE*open; close it, then uninstall again*") "the -Uninstall refusal does not name the build held open: $($stoppedUninstall.Output)"
    Assert-That (Test-Path -LiteralPath $fileOfBuildE) 'a build with a file held open was removed in part by -Uninstall'
    Assert-That (-not (Test-BuildIsInstalled $buildD)) 'the test needs current to stand for a build -Uninstall removed'
    $commitF = Get-CommitNamed 'f'
    $buildF = Get-BuildOf '1.0.5' $commitF
    New-Release '1.0.5' $commitF
    Publish-On 'latest-windows' '1.0.5'
    $installedOver = Invoke-Installer
    Assert-That $installedOver.Succeeded "installing after a stopped -Uninstall failed: $($installedOver.Output)"
    Assert-That ((Get-CurrentBuild) -eq $buildF) "current does not stand for $buildF after a stopped -Uninstall"
    Write-Pass 'an -Uninstall stopped by an open file removes no build in part, and the next release installs over it'

    # --- -Uninstall has the camera removed before the builds that can ---
    $installedCameras = Join-Path $localApplicationData 'Tatolab\virtual-camera'
    $openInAProgram = Join-Path $installedCameras 'open-in-a-program'
    New-Item -ItemType File -Path $openInAProgram -Force | Out-Null
    $uninstalledUnderACall = Invoke-Installer '-Uninstall'
    Assert-That (-not $uninstalledUnderACall.Succeeded) '-Uninstall went ahead while a program had the camera open'
    Assert-That ($uninstalledUnderACall.Words -like '*a program still has Tato Studio Camera open*close it, then uninstall again*') "the -Uninstall refusal does not name the camera: $($uninstalledUnderACall.Output)"
    Assert-That (Test-BuildIsInstalled $buildF) 'a -Uninstall refused for the camera removed the build that removes it'
    Remove-Item -LiteralPath $openInAProgram
    Write-Pass '-Uninstall refuses while a program has the camera open, and keeps the builds'

    # --- -Uninstall leaves the state folder ---
    $recordedProject = Join-Path $localApplicationData 'Tatolab\projects\a-recorded-project'
    New-Item -ItemType File -Path $recordedProject -Force | Out-Null
    $uninstalled = Invoke-Installer '-Uninstall'
    Assert-That $uninstalled.Succeeded "-Uninstall failed: $($uninstalled.Output)"
    Assert-That (-not (Test-Path -LiteralPath $installFolder)) '-Uninstall left the installed builds'
    Assert-That (-not (Test-Path -LiteralPath $installedCameras)) '-Uninstall left the camera'
    Assert-That ($uninstalled.Words -like '*Tato Studio Camera is removed.*') "-Uninstall did not say the camera is removed: $($uninstalled.Output)"
    Assert-That (Test-Path -LiteralPath $recordedProject) '-Uninstall removed the state folder'
    Assert-That ((Get-PersonsPath) -ceq $pathOfTheTest) "-Uninstall did not put the Path back: $(Get-PersonsPath)"
    Write-Pass '-Uninstall removes the camera, the files and the Path entry, and leaves the state folder'

    # --- a camera no installed build can remove does not keep the builds ---
    $installedAgain = Invoke-Installer
    Assert-That $installedAgain.Succeeded "installing after -Uninstall failed: $($installedAgain.Output)"
    New-Item -ItemType File -Path (Join-Path $installedCameras 'refused') -Force | Out-Null
    $uninstalledWithoutTheCamera = Invoke-Installer '-Uninstall'
    Assert-That $uninstalledWithoutTheCamera.Succeeded "-Uninstall failed over the camera: $($uninstalledWithoutTheCamera.Output)"
    Assert-That (-not (Test-Path -LiteralPath $installFolder)) '-Uninstall left the builds over the camera'
    Assert-That ($uninstalledWithoutTheCamera.Words -like '*Tato Studio Camera stays among your cameras*the registry refused a change*') "-Uninstall did not say the camera stays: $($uninstalledWithoutTheCamera.Output)"
    Write-Pass '-Uninstall says so where no installed build can remove the camera, and removes the rest'

    # --- an installed Tato Studio keeps the one camera they share ---
    Remove-Item -LiteralPath (Join-Path $installedCameras 'refused')
    New-Item -ItemType File -Path (Join-Path $installedCameras 'of-tato-studio') -Force | Out-Null
    New-Item -ItemType File -Path (Join-Path $localApplicationData 'tato-studio\bin\tatolab.exe') -Force | Out-Null
    $installedBesideStudio = Invoke-Installer
    Assert-That $installedBesideStudio.Succeeded "installing beside Tato Studio failed: $($installedBesideStudio.Output)"
    $uninstalledBesideStudio = Invoke-Installer '-Uninstall'
    Assert-That $uninstalledBesideStudio.Succeeded "-Uninstall beside Tato Studio failed: $($uninstalledBesideStudio.Output)"
    Assert-That (Test-Path -LiteralPath $installedCameras) '-Uninstall took the camera from an installed Tato Studio'
    Write-Pass '-Uninstall leaves the camera to an installed Tato Studio'
} finally {
    if ($null -ne $standInRuntime -and -not $standInRuntime.HasExited) { Stop-Process -Id $standInRuntime.Id; $standInRuntime.WaitForExit() }
    if ($null -ne $releaseServer) { Stop-Process -Id $releaseServer.Id -ErrorAction SilentlyContinue }
    $env:LOCALAPPDATA = $localApplicationDataBeforeTheTest
    Set-PersonsPath $pathBeforeTheTest $kindOfThePathBeforeTheTest
    Remove-Item -LiteralPath $testFolder -Recurse -Force -ErrorAction SilentlyContinue
}
