param(
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\dnshe-tool"
)

$ErrorActionPreference = "Stop"

$VERSION = "1.0.0"
$REPO = "jdjdhdh82727/dnshe-tool"
$ARCHIVE = "dnshe-tool-windows-amd64.zip"
$URL = "https://github.com/$REPO/releases/download/v$VERSION/$ARCHIVE"

$TEMP_DIR = Join-Path $env:TEMP "dnshe-tool-install"
$ZIP_FILE = Join-Path $TEMP_DIR $ARCHIVE
$EXE_FILE = Join-Path $InstallDir "dnshe-tool.exe"

function Info($Message) {
    Write-Host "[INFO] $Message" -ForegroundColor Green
}

function Fail($Message) {
    throw $Message
}

try {
    if (-not [Environment]::Is64BitOperatingSystem) {
        Fail "64-bit Windows is required."
    }

    if ($env:PROCESSOR_ARCHITECTURE -ne "AMD64") {
        Fail "This release supports Windows AMD64 only."
    }

    Info "Installing dnshe-tool v$VERSION"

    if (Test-Path $TEMP_DIR) {
        Remove-Item $TEMP_DIR -Recurse -Force
    }

    New-Item -ItemType Directory -Path $TEMP_DIR -Force |
        Out-Null

    Info "Downloading Windows AMD64 archive..."

    Invoke-WebRequest -Uri $URL -OutFile $ZIP_FILE

    Info "Extracting archive..."

    Expand-Archive `
        -Path $ZIP_FILE `
        -DestinationPath $TEMP_DIR `
        -Force

    $Binary = Get-ChildItem `
        -Path $TEMP_DIR `
        -Filter "dnshe-tool.exe" `
        -Recurse |
        Select-Object -First 1

    if (-not $Binary) {
        Fail "dnshe-tool.exe was not found in archive."
    }

    New-Item -ItemType Directory -Path $InstallDir -Force |
        Out-Null

    Copy-Item `
        -Path $Binary.FullName `
        -Destination $EXE_FILE `
        -Force

    # Add installation directory to user PATH
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")

    $PathEntries = @()
    if ($UserPath) {
        $PathEntries = @($UserPath -split ";" | Where-Object { $_ })
    }

    $AlreadyPresent = $false

    foreach ($Entry in $PathEntries) {
        if ($Entry.TrimEnd("\") -ieq $InstallDir.TrimEnd("\")) {
            $AlreadyPresent = $true
            break
        }
    }

    if (-not $AlreadyPresent) {
        $NewPath = (@($PathEntries) + $InstallDir) -join ";"

        [Environment]::SetEnvironmentVariable(
            "Path",
            $NewPath,
            "User"
        )
    }

    # Update current PowerShell session
    if (($env:Path -split ";") -notcontains $InstallDir) {
        $env:Path = "$InstallDir;$env:Path"
    }

    Info "Installation completed successfully!"

    Write-Host ""
    Write-Host "  Binary: $EXE_FILE"
    Write-Host "  Verify: dnshe-tool --version"
    Write-Host "  Tip:    dnshe-tool completion --install"
    Write-Host ""
    Write-Host "Restart PowerShell if the command is not recognized."
}
catch {
    Write-Host "[ERROR] $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
finally {
    if (Test-Path $TEMP_DIR) {
        Remove-Item $TEMP_DIR -Recurse -Force
    }
}
