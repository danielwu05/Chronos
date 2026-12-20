$ErrorActionPreference = "Continue"
Set-Location C:\Users\daniel\chronos-src
"start $(Get-Date)" | Out-File C:\Users\daniel\relbuild.log
Get-Process chronos_app -ErrorAction SilentlyContinue | Stop-Process -Force
Push-Location rust; cargo build --release --bin chronos_guard_win *>> C:\Users\daniel\relbuild.log; Pop-Location
if ($LASTEXITCODE -ne 0) { "CARGO FAIL" | Out-File -Append C:\Users\daniel\relbuild.log; exit 1 }
flutter pub get *>> C:\Users\daniel\relbuild.log
$ver = (Select-String -Path pubspec.yaml -Pattern "^version:\s*([0-9.]+)").Matches[0].Groups[1].Value
flutter build windows --release --no-tree-shake-icons --build-name $ver --dart-define=CHRONOS_VERSION=$ver *>> C:\Users\daniel\relbuild.log
if ($LASTEXITCODE -ne 0) { "FLUTTER FAIL" | Out-File -Append C:\Users\daniel\relbuild.log; exit 1 }
Copy-Item rust\target\release\chronos_guard_win.exe build\windows\x64\runner\Release\chronos_guard_win.exe -Force
& "C:\Users\daniel\AppData\Local\Programs\Inno Setup 6\ISCC.exe" "/DMyAppVersion=1.3.0" windows\installer\chronos.iss *>> C:\Users\daniel\relbuild.log
"ISCC exit $LASTEXITCODE" | Out-File -Append C:\Users\daniel\relbuild.log
"end $(Get-Date)" | Out-File -Append C:\Users\daniel\relbuild.log
