# Closes the window of a program, as somebody would with the mouse: close-window.ps1 ID
# For test.mjs, which opens it in conhost.exe. In Windows Terminal, a program has no window of its own.
param([uint32]$id)
$ErrorActionPreference = 'Stop'
$windows = Add-Type -Namespace Close -Name Calls -PassThru -MemberDefinition @'
[DllImport("kernel32")] public static extern bool FreeConsole();
[DllImport("kernel32")] public static extern bool AttachConsole(uint id);
[DllImport("kernel32")] public static extern IntPtr GetConsoleWindow();
[DllImport("user32")] public static extern bool PostMessage(IntPtr window, uint what, IntPtr a, IntPtr b);
'@
[void]$windows::FreeConsole()
if (!$windows::AttachConsole($id)) { throw "the program $id has no window" }
$window = $windows::GetConsoleWindow()
# Otherwise this script ends as well.
[void]$windows::FreeConsole()
$close = 0x10
if (!$windows::PostMessage($window, $close, [IntPtr]::Zero, [IntPtr]::Zero)) { throw "the window of $id does not close" }
