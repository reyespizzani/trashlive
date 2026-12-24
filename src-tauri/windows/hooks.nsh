; Windows caches icons by file path, so after an update the shortcuts and the
; taskbar would keep showing the icon of the previous version. This tells the
; shell that the executable changed and makes it reload its icons.
!macro NSIS_HOOK_POSTINSTALL
  ; SHCNE_UPDATEITEM, SHCNF_PATHW | SHCNF_FLUSH
  System::Call 'shell32::SHChangeNotify(i 0x00002000, i 0x1005, w "$INSTDIR\${MAINBINARYNAME}.exe", p 0)'
  ; SHCNE_ASSOCCHANGED, SHCNF_IDLIST | SHCNF_FLUSH
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
!macroend
