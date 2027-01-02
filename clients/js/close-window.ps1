# Closes the window of a program, as somebody would with the mouse: close-window.ps1 ID
# For test.mjs. On a computer without a screen there may be no window, and then it is Ctrl+C.
param([uint32]$id)
$ErrorActionPreference = 'Stop'
$calls = @'
[DllImport("kernel32")] public static extern bool FreeConsole();
[DllImport("kernel32")] public static extern bool AttachConsole(uint id);
[DllImport("kernel32")] public static extern IntPtr GetConsoleWindow();
[DllImport("kernel32")] public static extern bool SetConsoleCtrlHandler(IntPtr handler, bool add);
[DllImport("kernel32")] public static extern bool GenerateConsoleCtrlEvent(uint what, uint group);
[DllImport("user32")] public static extern bool PostMessage(IntPtr window, uint what, IntPtr a, IntPtr b);
'@
$windows = Add-Type -Namespace Close -Name Calls -MemberDefinition $calls -PassThru
$out = [Console]::Out
$none = [IntPtr]::Zero
[void]$windows::FreeConsole()
if (!$windows::AttachConsole($id)) { throw "the program $id has no window" }
$window = $windows::GetConsoleWindow()
if ($window -ne $none) {
  [void]$windows::FreeConsole()
  $done = $windows::PostMessage($window, 0x10, $none, $none)
  $out.WriteLine("closed its window: $done")
} else {
  [void]$windows::SetConsoleCtrlHandler($none, $true)
  $done = $windows::GenerateConsoleCtrlEvent(0, 0)
  $out.WriteLine("pressed Ctrl+C in it: $done")
}
