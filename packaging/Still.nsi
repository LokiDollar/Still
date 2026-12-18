Unicode true
RequestExecutionLevel user
ManifestDPIAware true
ManifestSupportedOS all
!include "WinVer.nsh"
!include "x64.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"
!addplugindir /x86-unicode "..\dist"

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Still.LokiDollar"
!define LEGACY "${UNINSTALL}_is1"
Name "Still"
Caption "Still Setup"
OutFile "..\dist\Still-Setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\Still"
Icon "..\assets\still.ico"
UninstallIcon "..\assets\still.ico"
VIProductVersion "${StillVersion}.0"
VIAddVersionKey "ProductName" "Still"
VIAddVersionKey "FileDescription" "Still Setup"
VIAddVersionKey "FileVersion" "${StillVersion}"
VIAddVersionKey "LegalCopyright" "LokiDollar"
SetCompressor /SOLID lzma
SetCompressorDictSize 32
ShowInstDetails nevershow
AutoCloseWindow true

Var desktopBox
Var startupBox
Var desktopLink
Var startupLink
Var migrate
Var updateMode
Var installComplete

Page custom Options SaveOptions
Page instfiles "" Progress FinishProgress
Page custom Ready Launch
UninstPage uninstConfirm
UninstPage instfiles

!macro CheckClosed
    ${If} ${FileExists} "$INSTDIR\still.exe"
        StrCpy $1 0
        retryOpen:
        System::Call 'kernel32::CreateFileW(w "$INSTDIR\still.exe", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
        ${If} $0 == -1
            ; The recorder starts setup immediately before its process exits.
            ${If} $updateMode != ""
            ${AndIf} $1 < 150
                IntOp $1 $1 + 1
                Sleep 100
                Goto retryOpen
            ${EndIf}
            MessageBox MB_ICONSTOP "Quit Still from the system tray and try again." /SD IDOK
            Abort
        ${EndIf}
        System::Call 'kernel32::CloseHandle(p r0)'
    ${EndIf}
!macroend

Function .onInit
    ${IfNot} ${IsNativeAMD64}
    ${AndIfNot} ${IsNativeARM64}
        MessageBox MB_ICONSTOP "Still needs 64-bit Windows." /SD IDOK
        Abort
    ${EndIf}
    ${IfNot} ${AtLeastBuild} 19041
        MessageBox MB_ICONSTOP "Still needs Windows 10 build 19041 or later." /SD IDOK
        Abort
    ${EndIf}
    SetRegView 64
    ${If} ${Silent}
        ${GetParameters} $0
        ${GetOptions} "$0" "/UPDATE=" $updateMode
        ${If} $updateMode != "tray"
        ${AndIf} $updateMode != "window"
            StrCpy $updateMode ""
        ${EndIf}
        ClearErrors
    ${EndIf}
    StrCpy $desktopLink 0
    StrCpy $startupLink 0
    IfFileExists "$DESKTOP\Still.lnk" 0 +2
        StrCpy $desktopLink 1
    IfFileExists "$SMSTARTUP\Still.lnk" 0 +2
        StrCpy $startupLink 1
    ReadRegStr $0 HKCU "${LEGACY}" "InstallLocation"
    ${If} $0 != ""
        GetFullPathName $0 "$0\."
        ${If} $0 != "$INSTDIR"
            MessageBox MB_ICONSTOP "Remove the earlier installation of Still from Windows Settings before setup. Your recordings and preferences will stay on this PC." /SD IDOK
            Abort
        ${EndIf}
        StrCpy $migrate 1
    ${EndIf}
FunctionEnd

Function Options
    InitPluginsDir
    File /oname=$PLUGINSDIR\Vista.png "Vista.png"
    File /oname=$PLUGINSDIR\still.ico "..\assets\still.ico"
    nsDialogs::Create 1018
    Pop $0
    ${NSD_CreateCheckBox} 0 0 100% 14u "Create a desktop shortcut"
    Pop $desktopBox
    ${NSD_SetState} $desktopBox $desktopLink
    ${NSD_CreateCheckBox} 0 20u 100% 14u "Start Still in the tray when I sign in"
    Pop $startupBox
    ${NSD_SetState} $startupBox $startupLink
    Vista::Page /NOUNLOAD 0 $0 "$PLUGINSDIR\Vista.png" "$PLUGINSDIR\still.ico" "Version ${StillVersion}    ·    Windows x64" "$INSTDIR" $desktopBox $startupBox
    nsDialogs::Show
FunctionEnd

Function SaveOptions
    !insertmacro CheckClosed
    ${NSD_GetState} $desktopBox $desktopLink
    ${NSD_GetState} $startupBox $startupLink
FunctionEnd

Function Progress
    FindWindow $0 "#32770" "" $HWNDPARENT
    Vista::Page /NOUNLOAD 1 $0
FunctionEnd

Function FinishProgress
    ${If} $installComplete != 1
        FindWindow $0 "#32770" "" $HWNDPARENT
        Vista::Page /NOUNLOAD 3 $0
        Abort
    ${EndIf}
FunctionEnd

Function Ready
    nsDialogs::Create 1018
    Pop $0
    Vista::Page /NOUNLOAD 2 $0
    nsDialogs::Show
FunctionEnd

Function Launch
    Exec '"$INSTDIR\still.exe"'
FunctionEnd

Section "Still"
    ${If} ${Silent}
        !insertmacro CheckClosed
    ${EndIf}
    SetOutPath "$INSTDIR"
    SetOverwrite on
    AllowSkipFiles off
    ; Extract both binaries before replacing either one.
    File /oname=still.new "..\target\x86_64-pc-windows-msvc\release\still.exe"
    File "..\LICENSE"
    File "..\assets\OFL.txt"
    File "..\dist\THIRD-PARTY-NOTICES.html"
    File "..\dist\FFmpeg-LICENSE.txt"
    File "..\dist\FFmpeg-README.txt"
    File /oname=ffmpeg.new "..\dist\ffmpeg.exe"
    ; MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH on the same volume.
    System::Call 'kernel32::MoveFileExW(w "$INSTDIR\ffmpeg.new", w "$INSTDIR\ffmpeg.exe", i 9) i.r0'
    ${If} $0 == 0
        Abort "Could not replace FFmpeg."
    ${EndIf}
    System::Call 'kernel32::MoveFileExW(w "$INSTDIR\still.new", w "$INSTDIR\still.exe", i 9) i.r0'
    ${If} $0 == 0
        Abort "Could not replace Still."
    ${EndIf}
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateShortcut "$SMPROGRAMS\Still.lnk" "$INSTDIR\still.exe"
    ${If} $desktopLink == 1
        CreateShortcut "$DESKTOP\Still.lnk" "$INSTDIR\still.exe"
    ${Else}
        Delete "$DESKTOP\Still.lnk"
    ${EndIf}
    ${If} $startupLink == 1
        CreateShortcut "$SMSTARTUP\Still.lnk" "$INSTDIR\still.exe" "--tray"
    ${Else}
        Delete "$SMSTARTUP\Still.lnk"
    ${EndIf}
    WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Still"
    WriteRegStr HKCU "${UNINSTALL}" "Publisher" "LokiDollar"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${StillVersion}"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\still.exe"
    WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
    ${If} $migrate == 1
        DeleteRegKey HKCU "${LEGACY}"
        Delete "$INSTDIR\unins000.dat"
        Delete "$INSTDIR\unins000.exe"
    ${EndIf}
    StrCpy $installComplete 1
SectionEnd

Function .onInstSuccess
    ${If} $updateMode == "tray"
        Exec '"$INSTDIR\still.exe" --tray --updated'
    ${ElseIf} $updateMode == "window"
        Exec '"$INSTDIR\still.exe" --updated'
    ${EndIf}
FunctionEnd

Function .onInstFailed
    Delete "$INSTDIR\still.new"
    Delete "$INSTDIR\ffmpeg.new"
    ${If} $updateMode == "tray"
        Exec '"$INSTDIR\still.exe" --tray --update-failed'
    ${ElseIf} $updateMode == "window"
        Exec '"$INSTDIR\still.exe" --update-failed'
    ${EndIf}
FunctionEnd

Function un.onInit
    SetRegView 64
    !insertmacro CheckClosed
FunctionEnd

Section "Uninstall"
    Delete "$SMPROGRAMS\Still.lnk"
    Delete "$SMSTARTUP\Still.lnk"
    Delete "$DESKTOP\Still.lnk"
    Delete "$INSTDIR\still.exe"
    Delete "$INSTDIR\ffmpeg.exe"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\OFL.txt"
    Delete "$INSTDIR\FFmpeg-LICENSE.txt"
    Delete "$INSTDIR\FFmpeg-README.txt"
    Delete "$INSTDIR\THIRD-PARTY-NOTICES.html"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd
