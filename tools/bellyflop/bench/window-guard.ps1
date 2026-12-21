# Run manually on an unlocked Windows test desktop. Only the two synthetic forms are targeted.
param([Parameter(Mandatory=$true)][string]$Exe)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
$dir=Join-Path $env:TEMP ('dispatch-window-fixture-'+[guid]::NewGuid())
$null=New-Item -ItemType Directory -Path $dir
$tag="Dispatch fixture $([guid]::NewGuid().ToString('N').Substring(0,8))"
function New-TestForm([string]$label,[int]$x) {
    $f=New-Object Windows.Forms.Form
    $f.Text=$tag
    $f.StartPosition='Manual'
    $f.Left=$x
    $f.Top=110
    $f.Width=340
    $f.Height=160
    $b=New-Object Windows.Forms.Button
    $b.Text=$label
    $b.Width=230
    $b.Add_Click({$this.FindForm().Close()})
    $f.Controls.Add($b)
    $f.Show()
    return $f
}
function Invoke-TestRpc([string]$method,$params){
    $script:counter++
    $p.StandardInput.WriteLine((@{jsonrpc='2.0';id=$script:counter;method=$method;params=$params}|ConvertTo-Json -Depth 10 -Compress))
    $limit=[DateTime]::UtcNow.AddSeconds(18)
    do {
        $read=$p.StandardOutput.ReadLineAsync()
        while(!$read.IsCompleted) {
            if([DateTime]::UtcNow -gt $limit){throw 'fixture timed out'}
            [Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 15
        }
        if(!$read.Result){throw 'MCP process stopped'}
        $reply=ConvertFrom-Json $read.Result
    }while($reply.id -ne $script:counter)
    return $reply.result
}
function Invoke-WindowTool([string]$tool,$arguments){
    $r=Invoke-TestRpc 'tools/call' @{name=$tool;arguments=$arguments}
    return $r.content[0].text
}
$si=[Diagnostics.ProcessStartInfo]::new((Resolve-Path $Exe).Path,'mcp')
$si.UseShellExecute=$false
$si.CreateNoWindow=$true
$si.WindowStyle='Hidden'
$si.RedirectStandardInput=$true
$si.RedirectStandardOutput=$true
$si.EnvironmentVariables['DISPATCH_BELLYFLOP_SETTINGS']=Join-Path $dir 'settings.json'
$si.EnvironmentVariables['BELLYFLOP_INNER']='1'
$si.EnvironmentVariables['DISPATCH_HOME']=$dir
Set-Content -Path "$dir/settings.json" -Value '{"driver":"self","pointer":"own","touch":"pause","vision":""}' -Encoding ASCII
$p=[Diagnostics.Process]::Start($si)
try{
    $null=Invoke-TestRpc 'initialize' @{protocolVersion='2024-11-05';capabilities=@{};clientInfo=@{name='fixture';version='1'}}
    $p.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized"}')
    $a=New-TestForm 'Close first fixture' 100
    $b=New-TestForm 'Close second fixture' 460
    $wins=Invoke-WindowTool 'windows' @{}
    $ids=[regex]::Matches($wins,('\[(w\d+)\] "' + [regex]::Escape($tag) + '"'))
    if($ids.Count -ne 2){throw "expected two matching windows, saw $($ids.Count)"}
    if((Invoke-WindowTool 'focus' @{window=$tag}) -notmatch 'Multiple matching'){throw 'ambiguous title accepted'}
    $key=$ids[0].Groups[1].Value
    $seen=Invoke-WindowTool 'focus' @{window=$key}
    if($seen -match 'Close first fixture'){$target=$a;$other=$b}elseif($seen -match 'Close second fixture'){$target=$b;$other=$a}else{throw 'fixture did not get focus'}
    $other.Activate()
    [Windows.Forms.Application]::DoEvents()
    $blocked=Invoke-WindowTool 'wait' @{seconds=0.1}
    if($blocked -notmatch 'TARGET_CHANGED' -or $blocked -match 'Close .* fixture'){throw 'focus change failed'}
    $seen=Invoke-WindowTool 'focus' @{window=$key}
    if($seen -notmatch 'Close (first|second) fixture'){throw 'could not restore fixture'}
    $target.Close()
    [Windows.Forms.Application]::DoEvents()
    foreach($name in 'wait','look'){
        $blocked=Invoke-WindowTool $name @{}
        if($blocked -notmatch 'TARGET_CLOSED' -or $blocked -match 'Close .* fixture'){throw "closed target leaked on $name"}
    }
    if((Invoke-WindowTool 'focus' @{window=$key}) -notmatch 'No open window'){throw 'stale window accepted'}
    'PASS: duplicate titles, explicit selection, focus change, restore, closed target, stale handle'
}finally{
    foreach($f in $a,$b){if($f){$f.Dispose()}}
    $p.StandardInput.Close()
    if(!$p.WaitForExit(1500)){$p.Kill()}
    Add-Type -AssemblyName Microsoft.VisualBasic
    if((Split-Path $dir -Parent) -eq $env:TEMP -and (Split-Path $dir -Leaf) -like 'dispatch-window-fixture-*'){[Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($dir,'OnlyErrorDialogs','SendToRecycleBin')}
}
