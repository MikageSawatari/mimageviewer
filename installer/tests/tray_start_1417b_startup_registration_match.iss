; Pure matcher test. No installation or registry operation is performed.
#include "..\startup_registration_match.iss"

[Setup]
AppName=Startup registration matcher test
AppVersion=1.0
DefaultDirName={tmp}\miv-startup-registration-test
PrivilegesRequired=lowest
CreateUninstallRegKey=no
Uninstallable=no

[Code]
procedure Check(Value, ExePath: String; Expected: Boolean);
begin
  if StartupValuePointsTo(Value, ExePath) <> Expected then
    RaiseException('Startup registration matcher failed: ' + Value);
end;

function InitializeSetup(): Boolean;
begin
  Check('  "C:/Program Files/miv/mimageviewer.exe" --start-in-tray ', 'c:\PROGRAM FILES\MIV\mimageviewer.exe', True);
  Check('C:\miv\mimageviewer.exe --start-in-tray', 'C:\miv\mimageviewer.exe', True);
  Check('"C:\other\mimageviewer.exe" --start-in-tray', 'C:\miv\mimageviewer.exe', False);
  Check('"C:\miv\mimageviewer.exe"extra', 'C:\miv\mimageviewer.exe', False);
  Check('"C:\miv\mimageviewer.exe.bak" --start-in-tray', 'C:\miv\mimageviewer.exe', False);
  Log('Startup registration matcher passed');
  Result := False;
end;
