param(
    [string]$ProcessNameFilter = 'agy|cmdc|codex',
    [switch]$ListZombieOnly
)

$ErrorActionPreference = 'Stop'

function Get-ChildProcesses {
    Get-Process | Where-Object { $_.ProcessName -match $ProcessNameFilter }
}

function Assert-NoZombieChildren {
    $children = Get-ChildProcesses
    if ($children) {
        Write-Host "남아 있는 자식 프로세스 count: $($children.Count)"
        $children | Select-Object Id, ProcessName, StartTime, CPU, Path | Format-Table -AutoSize
        exit 1
    } else {
        Write-Host "잔류 자식 프로세스 없음 (zombie 0)"
    }
}

Write-Host "== Gate 2 보조 검증 스크립트 =="
Write-Host "대상 프로세스 필터: $ProcessNameFilter"

if ($ListZombieOnly) {
    Assert-NoZombieChildren
    return
}

Write-Host ""
Write-Host "1) 현재 프로세스 목록 (필터 대상)"
Get-ChildProcesses | Select-Object Id, ProcessName, StartTime, Path | Format-Table -AutoSize

Write-Host ""
Write-Host "2) 잔류 자식 프로세스 점검 (종료 후 재확인용)"
try {
    Assert-NoZombieChildren
} catch {
    Write-Error $_
    exit 1
}

Write-Host ""
Write-Host "도우미 사용법:"
Write-Host "  .\verify_gate2.ps1                 # 현재 상태 + 잔류 점검"
Write-Host "  .\verify_gate2.ps1 -ListZombieOnly # 잔류 자식 프로세스만 점검"
exit 0
