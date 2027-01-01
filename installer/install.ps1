# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
#
# Installs the Tatolab runtime on a Windows PC without Tato Studio, which runs
# the runtime it carries itself:
#
#   irm https://get.tatolab.com/install.ps1 | iex
#
# It needs no administrator. Each build is installed into a folder of its own,
# <version>-<commit>, in %LOCALAPPDATA%\Programs\Tatolab, and `current` is a
# junction to the newest, whose bin folder is put last on your Path. It
# registers no service and starts no runtime: run `tatolabd` yourself. A
# runtime already running keeps its build until it is restarted. The build
# before is kept and older ones are removed. Uninstall with
#
#   & ([scriptblock]::Create((irm https://get.tatolab.com/install.ps1))) -Uninstall
#
# which removes the installed files and takes Tato Studio Camera off your
# cameras, unless Tato Studio is installed too. Of %LOCALAPPDATA%\Tatolab, where
# the runtime keeps its projects and logs, it removes the camera's folder alone.
#
# -Channel dev|nightly|stable installs the version that release channel serves:
# stable (the default) is the tested release, nightly the newest once a day, and
# dev every change as it merges.
#
#   & ([scriptblock]::Create((irm https://get.tatolab.com/install.ps1))) -Channel nightly
#
# TATOLAB_INSTALL_VERSION installs that release rather than a channel's.
# TATOLAB_INSTALL_BASE_URL serves the releases from somewhere else, which is
# how the installer's own tests run it against a release they made.

param(
    [string] $Channel = 'stable',
    [switch] $Uninstall
)

# Run through `iex`, this is the person's own session: everything below is in a script block so no
# preference or function is left behind in it, and nothing calls `exit`, which would close their terminal.
& {
    param([string] $Channel, [bool] $Uninstall)

    Set-StrictMode -Version 3.0
    $ErrorActionPreference = 'Stop'
    # Windows PowerShell redraws its progress bar for every block read, which makes a large download many times slower.
    $ProgressPreference = 'SilentlyContinue'

    $installBaseUrl = 'https://get.tatolab.com'
    if ($env:TATOLAB_INSTALL_BASE_URL) { $installBaseUrl = $env:TATOLAB_INSTALL_BASE_URL.TrimEnd('/') }

    $streamlibCommitFileName = 'streamlib-commit'
    # What a runtime unit must carry.
    $requiredMembersOfAUnit = @(
        'bin\tatolabd.exe'
        'bin\tatolab.exe'
        'bin\uv.exe'
        'lib\tatolab\lend'
        'lib\tatolab\lend\tatolab\runtime\_vulkan_driver\lvp_icd.x86_64.json'
        $streamlibCommitFileName
    )

    function Stop-WithARefusal([string] $words) {
        throw "tatolab install: $words"
    }

    # The file on the release server naming the version a channel serves on Windows, which is an
    # earlier one than on the other systems while a release has no Windows build.
    function Get-ChannelPointerName([string] $channelName) {
        if ($channelName -ceq 'stable') { return 'latest-windows' }
        if ($channelName -ceq 'dev' -or $channelName -ceq 'nightly') { return "$channelName-windows" }
        Stop-WithARefusal "no release channel named ``$channelName``; the channels are dev, nightly and stable"
    }

    function Save-Download([string] $url, [string] $file) {
        for ($attempt = 1; ; $attempt++) {
            try {
                # The release server redirects nowhere, so a redirect, which could leave https, is refused.
                Invoke-WebRequest -Uri $url -OutFile $file -UseBasicParsing -MaximumRedirection 0
                return
            } catch {
                if ($attempt -ge 3) { Stop-WithARefusal "could not download ${url}: $($_.Exception.Message)" }
                Start-Sleep -Seconds $attempt
            }
        }
    }

    # --- this machine -----------------------------------------------------------

    function Assert-ThisMachineHasARuntimeBuild {
        # PowerShell started as a 32-bit program names the machine's own architecture in the second.
        $architecture = $env:PROCESSOR_ARCHITECTURE
        if ($env:PROCESSOR_ARCHITEW6432) { $architecture = $env:PROCESSOR_ARCHITEW6432 }
        if ($architecture -ne 'AMD64') {
            Stop-WithARefusal "there is no Tatolab runtime for $architecture Windows yet; x64 is the only Windows build"
        }
        if (-not $env:LOCALAPPDATA) { Stop-WithARefusal 'LOCALAPPDATA is not set, so there is no folder to install into' }
    }

    function Remove-Folder([string] $folder) {
        if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force }
    }

    # A folder cannot be moved while a virus scanner still reads a program that just ran from it.
    function Move-FolderOnceNothingReadsIt([string] $folder, [string] $destination, [int] $mostAttempts = 20) {
        for ($attempt = 1; ; $attempt++) {
            try {
                [IO.Directory]::Move($folder, $destination)
                return
            } catch {
                if ($attempt -ge $mostAttempts) { throw }
                Start-Sleep -Milliseconds 500
            }
        }
    }

    # Removes a junction and never what it stands for.
    function Remove-Junction([string] $junction) {
        if (Test-Path -LiteralPath $junction) { [IO.Directory]::Delete($junction) }
    }

    # The build the junction `$junctionName` stands for, or `$null`.
    function Get-BuildAJunctionStandsFor([string] $junctionName) {
        $junction = Get-Item -LiteralPath (Join-Path $installFolder $junctionName) -Force -ErrorAction SilentlyContinue
        if ($null -eq $junction) { return $null }
        $target = @($junction.Target)[0]
        if (-not $target) { return $null }
        return Split-Path -Leaf $target
    }

    function Set-JunctionToABuild([string] $junctionName, [string] $build) {
        $junction = Join-Path $installFolder $junctionName
        Remove-Junction $junction
        New-Item -ItemType Junction -Path $junction -Value (Join-Path $installFolder $build) | Out-Null
    }

    # Windows lets no one write to the file of a program that is running.
    function Test-ProgramIsRunning([string] $program) {
        if (-not (Test-Path -LiteralPath $program)) { return $false }
        try {
            [IO.File]::Open($program, 'Open', 'ReadWrite', 'ReadWrite').Dispose()
            return $false
        } catch {
            return $true
        }
    }

    function Get-InstalledBuilds {
        if (-not (Test-Path -LiteralPath $installFolder)) { return }
        Get-ChildItem -LiteralPath $installFolder -Directory -Force |
            Where-Object { -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -and -not $_.Name.StartsWith('.') } |
            ForEach-Object { $_.Name }
    }

    # The names of the programs running from `$build`.
    function Get-ProgramsRunningFrom([string] $build) {
        Get-ChildItem -LiteralPath (Join-Path $installFolder "$build\bin") -Filter '*.exe' -File -ErrorAction SilentlyContinue |
            Where-Object { Test-ProgramIsRunning $_.FullName } |
            ForEach-Object { $_.Name }
    }

    # --- the person's Path --------------------------------------------------------

    # Puts `$commandFolder` last on the person's own Path, or takes it off, keeping each %NAME% in it as it is written.
    function Set-CommandFolderOnThePath([bool] $isOnThePath) {
        $environmentKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
        try {
            $path = [string] $environmentKey.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
            $kind = 'ExpandString'
            if ($environmentKey.GetValueNames() -contains 'Path') { $kind = $environmentKey.GetValueKind('Path') }
            $changedPath = Get-PathWithTheCommandFolder $path $isOnThePath
            if ($changedPath -ceq $path) { return }
            $environmentKey.SetValue('Path', $changedPath, $kind)
        } finally {
            $environmentKey.Dispose()
        }
        # Setting a variable this way tells Explorer, so a terminal opened from here on has the new Path.
        [Environment]::SetEnvironmentVariable('TATOLAB_INSTALL_PATH_CHANGED', '1', 'User')
        [Environment]::SetEnvironmentVariable('TATOLAB_INSTALL_PATH_CHANGED', $null, 'User')
    }

    function Get-PathWithTheCommandFolder([string] $path, [bool] $isOnThePath) {
        $folders = @($path.Split(';'))
        $otherFolders = @($folders | Where-Object { $_.TrimEnd('\') -ne $commandFolder })
        if (-not $isOnThePath) {
            if ($otherFolders.Count -eq $folders.Count) { return $path }
            return $otherFolders -join ';'
        }
        # Left where the person has it when it is listed already.
        if ($otherFolders.Count -ne $folders.Count) { return $path }
        return ($path.TrimEnd(';') + ';' + $commandFolder).TrimStart(';')
    }

    # --- the build ----------------------------------------------------------------

    function Get-ReleaseVersionToInstall([string] $downloadFolder) {
        if ($env:TATOLAB_INSTALL_VERSION) {
            $releaseVersion = $env:TATOLAB_INSTALL_VERSION -replace '^v', ''
        } else {
            $channelPointer = Get-ChannelPointerName $Channel
            $channelPointerFile = Join-Path $downloadFolder $channelPointer
            Save-Download "$installBaseUrl/$channelPointer" $channelPointerFile
            $releaseVersion = ([IO.File]::ReadAllText($channelPointerFile)).Trim()
        }
        if ($releaseVersion -notmatch '\A[0-9A-Za-z+][0-9A-Za-z.+-]*\z') { Stop-WithARefusal "``$releaseVersion`` is not a release version" }
        return $releaseVersion
    }

    function Expand-TheReleaseInto([string] $folder, [string] $downloadFolder) {
        $releaseVersion = Get-ReleaseVersionToInstall $downloadFolder
        $archiveName = "tatolab-runtime-$releaseVersion-x86_64-windows.tar.gz"
        $archiveUrl = "$installBaseUrl/releases/$releaseVersion/$archiveName"
        $archive = Join-Path $downloadFolder $archiveName
        Write-Host "Downloading Tatolab $releaseVersion"
        Save-Download $archiveUrl $archive
        Save-Download "$archiveUrl.sha256" "$archive.sha256"
        $expectedSha256 = ([IO.File]::ReadAllText("$archive.sha256")).Trim().Split(' ')[0]
        $actualSha256 = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
        if ($actualSha256 -ne $expectedSha256) {
            Stop-WithARefusal "$archiveName does not match its published sha256 (got $($actualSha256.ToLowerInvariant()), expected $expectedSha256)"
        }
        & $tar -xzf $archive -C $folder
        if ($LASTEXITCODE -ne 0) { Stop-WithARefusal "$archiveName could not be unpacked into $folder" }
        foreach ($requiredMember in $requiredMembersOfAUnit) {
            if (-not (Test-Path -LiteralPath (Join-Path $folder $requiredMember))) { Stop-WithARefusal "$archiveName carries no $requiredMember" }
        }
    }

    # The build a staged runtime unit is: its runtime's version and the first
    # twelve digits of the streamlib commit it names, which keep the paths below it short.
    function Get-BuildOfTheStagedUnit([string] $folder) {
        $runtimeVersionLine = "$(& (Join-Path $folder 'bin\tatolabd.exe') --version)"
        if ($LASTEXITCODE -ne 0) { Stop-WithARefusal "the runtime unit's tatolabd does not run here (exit code $LASTEXITCODE)" }
        if ($runtimeVersionLine -notmatch '\Atatolabd ([0-9A-Za-z+][0-9A-Za-z.+-]*)\z') {
            Stop-WithARefusal "the runtime unit's tatolabd names no version: $runtimeVersionLine"
        }
        $unitVersion = $Matches[1]
        $unitCommit = ([IO.File]::ReadAllText((Join-Path $folder $streamlibCommitFileName))).Trim()
        if ($unitCommit -cnotmatch '\A[0-9a-f]{40}\z') {
            Stop-WithARefusal "the runtime unit's $streamlibCommitFileName names no full commit: ``$unitCommit``"
        }
        return "$unitVersion-$($unitCommit.Substring(0, 12))"
    }

    # Removes `$build` and answers whether it did. A build is moved out of its name first, which
    # Windows refuses while anything inside is open: no build is left half removed under its name.
    function Remove-BuildNothingUses([string] $build) {
        $buildBeingRemoved = Join-Path $installFolder ".partial-removed-$PID-$build"
        try {
            Move-FolderOnceNothingReadsIt (Join-Path $installFolder $build) $buildBeingRemoved 4
        } catch {
            return $false
        }
        Remove-WhatIsLeftOf $buildBeingRemoved
        return $true
    }

    # What cannot be removed yet goes the next time this runs.
    function Remove-WhatIsLeftOf([string] $partialFolder) {
        Remove-Item -LiteralPath $partialFolder -Recurse -Force -ErrorAction SilentlyContinue
    }

    # Downloads the release into its build's folder and answers the build.
    function Install-TheReleaseIntoItsBuildFolder {
        New-Item -ItemType Directory -Path $installFolder -Force | Out-Null
        Get-ChildItem -LiteralPath $installFolder -Directory -Force -Filter '.partial-*' | ForEach-Object { Remove-WhatIsLeftOf $_.FullName }
        $partialBuildFolder = Join-Path $installFolder ".partial-$PID"
        $downloadFolder = Join-Path $installFolder ".partial-download-$PID"
        try {
            New-Item -ItemType Directory -Path $partialBuildFolder, $downloadFolder | Out-Null
            Expand-TheReleaseInto $partialBuildFolder $downloadFolder
            $build = Get-BuildOfTheStagedUnit $partialBuildFolder
            $buildFolder = Join-Path $installFolder $build
            if (Test-Path -LiteralPath $buildFolder) {
                Write-Host "Tatolab $build is already installed in $buildFolder"
            } else {
                Write-Host "Installing Tatolab $build into $buildFolder"
                Move-FolderOnceNothingReadsIt $partialBuildFolder $buildFolder
            }
            return $build
        } finally {
            Remove-Folder $partialBuildFolder
            Remove-Folder $downloadFolder
        }
    }

    # Removes every build but those in `$buildsToKeep`, keeping one a program still runs from.
    function Remove-EveryBuildBut([string[]] $buildsToKeep) {
        foreach ($installedBuild in @(Get-InstalledBuilds)) {
            if ($buildsToKeep -contains $installedBuild) { continue }
            $runningPrograms = @(Get-ProgramsRunningFrom $installedBuild)
            if ($runningPrograms.Count -gt 0) {
                Write-Host "Keeping Tatolab $installedBuild, which $($runningPrograms -join ', ') still runs from"
                continue
            }
            Write-Host "Removing Tatolab $installedBuild"
            if (-not (Remove-BuildNothingUses $installedBuild)) {
                Write-Host "Keeping Tatolab $installedBuild, whose files a program still has open"
            }
        }
    }

    function Install-Tatolab {
        Get-ChannelPointerName $Channel | Out-Null
        $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
        if (-not (Test-Path -LiteralPath $tar)) { Stop-WithARefusal "needs $tar, which Windows 10 has from version 1803 on" }

        $build = Install-TheReleaseIntoItsBuildFolder
        $buildBefore = Get-BuildAJunctionStandsFor 'current'
        # An -Uninstall a program stopped part way can leave `current` standing for a build it removed.
        if ($buildBefore -and $buildBefore -ne $build -and (Test-Path -LiteralPath (Join-Path $installFolder $buildBefore))) { Set-JunctionToABuild 'previous' $buildBefore }
        Set-JunctionToABuild 'current' $build
        Remove-EveryBuildBut @($build, (Get-BuildAJunctionStandsFor 'previous'))
        Set-CommandFolderOnThePath $true
        $env:Path = Get-PathWithTheCommandFolder $env:Path $true

        foreach ($installedBuild in @(Get-InstalledBuilds)) {
            if ($installedBuild -eq $build -or @(Get-ProgramsRunningFrom $installedBuild) -notcontains 'tatolabd.exe') { continue }
            Write-Host "A runtime is running Tatolab $installedBuild; it keeps that build until it is restarted, and runs $build the next time it starts."
        }
        Write-Host "Tatolab $build is installed. Start the runtime in a terminal of its own with:"
        Write-Host '  tatolabd'
        Write-Host 'then a project with:'
        Write-Host '  tatolab new my-project'
    }

    # Takes Tato Studio Camera off the person's cameras, which only an installed `tatolab` does. The one
    # camera serves Tato Studio's own runtime as well, so an installed Tato Studio keeps it.
    function Remove-VirtualCamera {
        if (Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA 'tato-studio\bin\tatolab.exe')) { return }
        $installedCameras = Join-Path $env:LOCALAPPDATA 'Tatolab\virtual-camera'
        $isInstalled = Test-Path -LiteralPath $installedCameras
        # Windows PowerShell makes words on standard error an error of this session's.
        $ErrorActionPreference = 'Continue'
        $words = ''
        foreach ($build in @(Get-BuildAJunctionStandsFor 'current') + @(Get-InstalledBuilds)) {
            if (-not $build) { continue }
            $tatolab = Join-Path $installFolder "$build\bin\tatolab.exe"
            if (-not (Test-Path -LiteralPath $tatolab)) { continue }
            $words = "$(& $tatolab enable-virtual-camera --remove 2>&1 | Out-String)".Trim()
            if ($LASTEXITCODE -ne 0) { continue }
            if (Test-Path -LiteralPath $installedCameras) {
                Stop-WithARefusal "a program still has Tato Studio Camera open, from $installedCameras; close it, then uninstall again"
            }
            if ($isInstalled) { Write-Host $words }
            return
        }
        # A build from before the camera has no way to remove it.
        if ($isInstalled) { Write-Host "Tato Studio Camera stays among your cameras, as no installed tatolab could remove it. $words" }
    }

    function Uninstall-Tatolab {
        foreach ($installedBuild in @(Get-InstalledBuilds)) {
            $runningPrograms = @(Get-ProgramsRunningFrom $installedBuild)
            if ($runningPrograms.Count -gt 0) {
                Stop-WithARefusal "$($runningPrograms -join ', ') is running from Tatolab $installedBuild in $installFolder; stop it, then uninstall"
            }
        }
        Remove-VirtualCamera
        foreach ($installedBuild in @(Get-InstalledBuilds)) {
            if (-not (Remove-BuildNothingUses $installedBuild)) {
                Stop-WithARefusal "a program still has files of Tatolab $installedBuild in $installFolder open; close it, then uninstall again"
            }
        }
        Remove-Junction (Join-Path $installFolder 'current')
        Remove-Junction (Join-Path $installFolder 'previous')
        Remove-Folder $installFolder
        Set-CommandFolderOnThePath $false
        $env:Path = Get-PathWithTheCommandFolder $env:Path $false
        Write-Host "Tatolab is uninstalled. Its state directory, with your comps' records and logs, is left in place:"
        Write-Host "  $(Join-Path $env:LOCALAPPDATA 'Tatolab')"
    }

    Assert-ThisMachineHasARuntimeBuild
    $installFolder = Join-Path $env:LOCALAPPDATA 'Programs\Tatolab'
    $commandFolder = Join-Path $installFolder 'current\bin'
    if ($Uninstall) { Uninstall-Tatolab } else { Install-Tatolab }
} -Channel $Channel -Uninstall $Uninstall.IsPresent
