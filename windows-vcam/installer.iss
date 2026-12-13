; CamCraft — Instalador de Windows (Inno Setup 6)
; Compilación: iscc /DAppVersion=0.1.5 windows-vcam\installer.iss

#ifndef AppVersion
  #define AppVersion "0.1.5"
#endif

[Setup]
AppId={{C4A3C2A1-7B8E-4F90-9A1B-C4A3C2A10002}
AppName=CamCraft
AppVersion={#AppVersion}
AppVerName=CamCraft {#AppVersion}
AppPublisher=nyckware
AppPublisherURL=https://github.com/nyckware/camcraft
AppSupportURL=https://github.com/nyckware/camcraft/issues
AppUpdatesURL=https://github.com/nyckware/camcraft/releases
DefaultDirName={autopf}\CamCraft
DefaultGroupName=CamCraft
AllowNoIcons=yes
LicenseFile=..\LICENSE
SetupIconFile=..\pc-app\assets\icon.ico
UninstallDisplayIcon={app}\camcraft-pc.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
OutputDir=..\dist
OutputBaseFilename=CamCraft-Setup-{#AppVersion}-x86_64
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\dist\win-bundle\camcraft-pc.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\win-bundle\camcraft-vcam.dll"; DestDir: "{app}"; Flags: ignoreversion regserver 64bit

[Icons]
Name: "{group}\CamCraft"; Filename: "{app}\camcraft-pc.exe"
Name: "{group}\{cm:UninstallProgram,CamCraft}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\CamCraft"; Filename: "{app}\camcraft-pc.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\camcraft-pc.exe"; Description: "{cm:LaunchProgram,CamCraft}"; Flags: nowait postinstall skipifsilent
