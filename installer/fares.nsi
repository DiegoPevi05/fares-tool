; Installer of Fares for one user, without administrator rights.
; Built by scripts\build-installer.ps1, which gives VERSION, EXE and OUT.
; NAME can be changed to try the installer next to a real installation.
Unicode true
!ifndef NAME
  !define NAME "Fares"
  !define DATA "fares"
!endif
!define PROGRAM "fares-gui.exe"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define GET_FFMPEG "winget install --id Gyan.FFmpeg.Essentials -e --silent --accept-source-agreements --accept-package-agreements"

!include MUI2.nsh
!include LogicLib.nsh
!include Sections.nsh
!include WinVer.nsh
!include x64.nsh
!include FileFunc.nsh

Name "${NAME}"
OutFile "${OUT}"
SetCompressor /SOLID lzma
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
BrandingText "${NAME} ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "${NAME}"
VIAddVersionKey FileDescription "${NAME} Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright ""

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_FINISHPAGE_TITLE "$(Ready)"
!define MUI_FINISHPAGE_TEXT "$(HowTo)"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${PROGRAM}"
!define MUI_FINISHPAGE_RUN_TEXT "$(OpenNow)"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "SpanishInternational"

!macro Text id english spanish
  LangString ${id} ${LANG_ENGLISH} "${english}"
  LangString ${id} ${LANG_SPANISH} "${spanish}"
  LangString ${id} ${LANG_SPANISHINTERNATIONAL} "${spanish}"
!macroend
!insertmacro Text Ready "${NAME} is ready" "${NAME} está listo"
!insertmacro Text HowTo "Press Ctrl+Alt+F in any program to open the menu around the mouse.$\r$\n$\r$\nTo use a mouse button instead, open the menu and click its center, then Shortcut.$\r$\n$\r$\n${NAME} has no window of its own: it waits in the background." "Pulsa Ctrl+Alt+F en cualquier programa para abrir la rueda donde está el ratón.$\r$\n$\r$\nPara usar un botón del ratón, abre la rueda y haz clic en el centro y luego en Shortcut.$\r$\n$\r$\n${NAME} no tiene ventana propia: espera en segundo plano."
!insertmacro Text OpenNow "Open the menu now" "Abrir la rueda ahora"
!insertmacro Text SecMain "${NAME}" "${NAME}"
!insertmacro Text SecStartup "Start with Windows" "Iniciar con Windows"
!insertmacro Text SecDesktop "Desktop shortcut" "Acceso directo en el escritorio"
!insertmacro Text SecFfmpeg "FFmpeg, to convert videos (download)" "FFmpeg, para convertir vídeos (descarga)"
!insertmacro Text AboutMain "The program." "El programa."
!insertmacro Text AboutStartup "The shortcut works as soon as you sign in." "El atajo funciona en cuanto inicias sesión."
!insertmacro Text AboutDesktop "Opens the menu." "Abre la rueda."
!insertmacro Text AboutFfmpeg "Installed with winget, from Gyan.dev. Accepts its terms. Needs the internet and stays if ${NAME} is removed." "Se instala con winget, desde Gyan.dev. Acepta sus condiciones. Necesita internet y se queda si quitas ${NAME}."
!insertmacro Text FfmpegFailed "${NAME} is installed, but FFmpeg could not be. Try later in a terminal:$\r$\n$\r$\nwinget install Gyan.FFmpeg.Essentials" "${NAME} está instalado, pero FFmpeg no se ha podido instalar. Prueba más tarde en una terminal:$\r$\n$\r$\nwinget install Gyan.FFmpeg.Essentials"
!insertmacro Text OldWindows "${NAME} needs Windows 10 or 11, 64 bits." "${NAME} necesita Windows 10 u 11 de 64 bits."
!insertmacro Text CannotWrite "Cannot replace ${PROGRAM}. Close ${NAME} and try again." "No se puede reemplazar ${PROGRAM}. Cierra ${NAME} e inténtalo otra vez."
!insertmacro Text RemoveData "Delete your settings, project list and clipboard history too?" "¿Borrar también tu configuración, la lista de proyectos y el historial del portapapeles?"

; Ends the program waiting in the background. Nothing in it can be lost; windows with work stay open.
!macro CloseMenu un
Function ${un}CloseMenu
  FindWindow $0 "" "${NAME} Menu"
  ${If} $0 <> 0
    System::Call 'user32::GetWindowThreadProcessId(p r0, *i .r1)'
    System::Call 'user32::PostMessage(p r0, i 0x10, p 0, p 0)'
    ; SYNCHRONIZE and PROCESS_TERMINATE
    System::Call 'kernel32::OpenProcess(i 0x100001, i 0, i r1) p .r2'
    ${If} $2 <> 0
      System::Call 'kernel32::WaitForSingleObject(p r2, i 3000) i .r3'
      ${If} $3 <> 0
        System::Call 'kernel32::TerminateProcess(p r2, i 0)'
        System::Call 'kernel32::WaitForSingleObject(p r2, i 3000)'
      ${EndIf}
      System::Call 'kernel32::CloseHandle(p r2)'
    ${EndIf}
  ${EndIf}
FunctionEnd
!macroend
!insertmacro CloseMenu ""
!insertmacro CloseMenu "un."

Section "$(SecMain)" Main
  SectionIn RO
  SetOutPath "$INSTDIR"
  Call CloseMenu
  Delete "$INSTDIR\old-*.exe"
  ; The program of an open window cannot be deleted, but it can be renamed.
  ClearErrors
  Delete "$INSTDIR\${PROGRAM}"
  ${If} ${Errors}
    System::Call 'kernel32::GetTickCount() i .r0'
    ClearErrors
    Rename "$INSTDIR\${PROGRAM}" "$INSTDIR\old-$0.exe"
    ${If} ${Errors}
      MessageBox MB_OK|MB_ICONSTOP "$(CannotWrite)" /SD IDOK
      SetErrorLevel 3
      Abort
    ${EndIf}
  ${EndIf}
  File "/oname=${PROGRAM}" "${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${PROGRAM}"

  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\${PROGRAM}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section "$(SecStartup)" Startup
  WriteRegStr HKCU "${RUN}" "${NAME}" '"$INSTDIR\${PROGRAM}" --background'
SectionEnd

Section /o "$(SecDesktop)" Desktop
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${PROGRAM}"
SectionEnd

Section /o "$(SecFfmpeg)" VideoTools
  nsExec::ExecToLog '${GET_FFMPEG}'
  Pop $0
  ; The second one: it is there already.
  ${If} $0 != 0
  ${AndIf} $0 != -1978335189
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(FfmpegFailed)" /SD IDOK
  ${EndIf}
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${Main} "$(AboutMain)"
  !insertmacro MUI_DESCRIPTION_TEXT ${Startup} "$(AboutStartup)"
  !insertmacro MUI_DESCRIPTION_TEXT ${Desktop} "$(AboutDesktop)"
  !insertmacro MUI_DESCRIPTION_TEXT ${VideoTools} "$(AboutFfmpeg)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
  ${IfNot} ${AtLeastWin10}
  ${OrIfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "$(OldWindows)" /SD IDOK
    Abort
  ${EndIf}
  ; An update keeps what was chosen before.
  ReadRegStr $0 HKCU "${UNINSTALL}" "UninstallString"
  ReadRegStr $1 HKCU "${RUN}" "${NAME}"
  ${If} $0 != ""
  ${AndIf} $1 == ""
    !insertmacro UnselectSection ${Startup}
  ${EndIf}
FunctionEnd

Section "Uninstall"
  Call un.CloseMenu
  Delete "$INSTDIR\old-*.exe"
  ClearErrors
  Delete "$INSTDIR\${PROGRAM}"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONSTOP "$(CannotWrite)" /SD IDOK
    SetErrorLevel 3
    Abort
  ${EndIf}
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"
  ReadRegStr $0 HKCU "${RUN}" "${NAME}"
  ${If} $0 == '"$INSTDIR\${PROGRAM}" --background'
    DeleteRegValue HKCU "${RUN}" "${NAME}"
  ${EndIf}
  DeleteRegKey HKCU "${UNINSTALL}"
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(RemoveData)" /SD IDNO IDNO keep
    RMDir /r "$APPDATA\${DATA}"
    RMDir /r "$LOCALAPPDATA\${DATA}"
  keep:
SectionEnd
