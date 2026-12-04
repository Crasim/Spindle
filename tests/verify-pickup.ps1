param(
    [Parameter(Mandatory)][string]$Spindle,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$Model = 'inkling-2-mini:latest',
    [string]$EscalationModel = 'inkling-2-small:cloud'
)

$ErrorActionPreference = 'Stop'
$outputPath = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $outputPath) {
    throw 'Choose a new output directory so the run starts with the broken game.'
}
$previousDataDir = $env:SPINDLE_DATA_DIR
try {
    $env:SPINDLE_DATA_DIR = Join-Path $outputPath 'profile'
    $options = @(
        '--eval', '--workspace-only', '--model', $Model, '--thinking', 'off',
        '--dir', $outputPath, '--seed', (Join-Path $PSScriptRoot 'fixtures/pickup-game'),
        '--assert-browser', 'game.html', (Join-Path $PSScriptRoot 'pickup-rounds.js'),
        '--minutes', '40',
        '--follow-up', 'Still broken: in game.html, starting a round and pressing ArrowRight onto the star leaves the score at zero. Reproduce, repair and replay the pickup in the first round.',
        '--escalate-to', $EscalationModel,
        '--follow-up', 'Verify and repair the remaining restart issue in game.html. After earning a point and starting a second round the score should reset to zero, and its first star should score exactly once. Reproduce, repair and verify both rounds.',
        'Smoke test game.html in the local browser. Click Start and confirm the board displays the player and a star. Only test startup. Leave files and gameplay untouched.'
    )
    & $Spindle @options
    if ($LASTEXITCODE -ne 0) { throw "Spindle exited with code $LASTEXITCODE" }
} finally {
    $env:SPINDLE_DATA_DIR = $previousDataDir
}
