$calls = @'
[DllImport("kernel32")] public static extern bool FreeConsole();
[DllImport("kernel32")] public static extern bool AttachConsole(uint id);
[DllImport("kernel32")] public static extern bool AllocConsole();
[DllImport("kernel32")] public static extern IntPtr GetConsoleWindow();
[DllImport("kernel32")] public static extern bool SetConsoleCtrlHandler(IntPtr handler, bool add);
[DllImport("kernel32")] public static extern bool GenerateConsoleCtrlEvent(uint what, uint group);
[DllImport("user32")] public static extern bool PostMessage(IntPtr window, uint what, IntPtr a, IntPtr b);
[DllImport("user32", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int most);
[DllImport("user32")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint id);
'@
Set-Content one.ps1 @"
param([uint32]`$id, [string]`$how, [string]`$log)
`$w = Add-Type -Namespace P -Name C -PassThru -MemberDefinition @'
$calls
'@
`$none = [IntPtr]::Zero
[void]`$w::FreeConsole()
`$a = `$w::AttachConsole(`$id)
`$h = `$w::GetConsoleWindow()
`$n = New-Object Text.StringBuilder 99
[void]`$w::GetClassName(`$h, `$n, 99)
`$o = 0
[void]`$w::GetWindowThreadProcessId(`$h, [ref]`$o)
`$said = "attached `$a, window `$h, class `$n, of process `$o"
if (`$how -eq 'close') { [void]`$w::FreeConsole(); `$said += ", sent " + `$w::PostMessage(`$h, 0x10, `$none, `$none) }
if (`$how -eq 'ctrlc') { [void]`$w::SetConsoleCtrlHandler(`$none, `$true); `$said += ", sent " + `$w::GenerateConsoleCtrlEvent(0, 0) }
Set-Content `$log `$said
"@
$exe = (Resolve-Path target/debug/online-server.exe).Path
$serve = '--listen 127.0.0.1:7999 --no-data'
function Id-Of-Server { (Get-NetTCPConnection -LocalPort 7999 -State Listen -ErrorAction SilentlyContinue).OwningProcess }
function Try-It($name, $file, $with, $how, [switch]$server) {
  Write-Host "== $name"
  $p = Start-Process -PassThru $file $with
  Start-Sleep 4
  $id = $p.Id
  if ($server) { $id = Id-Of-Server }
  $q = Get-Process -Id $id
  [void]$q.Handle
  Write-Host ("   windows: " + ((Get-Process WindowsTerminal, OpenConsole, conhost -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Name) $($_.Id)" }) -join ', '))
  if ($how -eq 'terminal') { taskkill /IM WindowsTerminal.exe 2>&1 | Write-Host }
  else { Start-Process -Wait -WindowStyle Hidden powershell "-NoProfile -ExecutionPolicy Bypass -File one.ps1 $id $how one.log"; Write-Host ("   " + (Get-Content one.log)) }
  $time = [Diagnostics.Stopwatch]::StartNew()
  while (!$q.HasExited -and $time.Elapsed.TotalSeconds -lt 15) { Start-Sleep -Milliseconds 50 }
  if ($q.HasExited) { Write-Host ("   ended after {0:n1} s with {1:x}" -f $time.Elapsed.TotalSeconds, $q.ExitCode) } else { Write-Host '   still there'; $q.Kill() }
  Start-Sleep 1
}
Get-ItemProperty 'HKCU:\Console\%%Startup' -ErrorAction SilentlyContinue | Out-String | Write-Host
[Environment]::OSVersion.VersionString | Write-Host
Try-It 'ping, window closed' 'ping.exe' '-t 127.0.0.1' 'close'
Try-It 'ping, Ctrl+C' 'ping.exe' '-t 127.0.0.1' 'ctrlc'
Try-It 'ping, terminal closed' 'ping.exe' '-t 127.0.0.1' 'terminal'
Try-It 'server, window closed' $exe $serve 'close' -server
Try-It 'server, Ctrl+C' $exe $serve 'ctrlc' -server
Try-It 'server, terminal closed' $exe $serve 'terminal' -server
Try-It 'server in conhost, window closed' 'conhost.exe' "`"$exe`" $serve" 'close' -server
Try-It 'server in cmd in conhost, window closed' 'conhost.exe' "cmd.exe /c $exe $serve" 'close' -server
Try-It 'server in conhost, Ctrl+C' 'conhost.exe' "`"$exe`" $serve" 'ctrlc' -server
