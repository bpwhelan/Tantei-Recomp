// Separate audout (movie audio) from audren (game BGM/SFX) so both 48 kHz
// streams mix in parallel instead of stuffing 96 kHz into one 48 kHz FIFO,
// which backpressured RequestUpdateAudioRenderer to ~1.85 s while holding the
// game's audio mutex (stalling movies to ~0.5 FPS present / ~13 FPS decode).
pub const AUDOUT_MIX_EDITS: &[(&str, &str)] = &[
    (
        "static SwrAudioQueue output_queue;",
        "static SwrAudioQueue output_queue, audout_queue;",
    ),
    (
        "    float pcm[SWR_AUDIO_FRAMES*2];\n    pm_lock(&queue_lock); swr_aq_render(&output_queue,pcm,SWR_AUDIO_FRAMES,g_opt_audio_slowdown); pm_unlock(&queue_lock);\n    host_write(pcm,SWR_AUDIO_FRAMES);",
        "    float pcm[SWR_AUDIO_FRAMES*2], out_pcm[SWR_AUDIO_FRAMES*2];\n    pm_lock(&queue_lock);\n    swr_aq_render(&output_queue,pcm,SWR_AUDIO_FRAMES,g_opt_audio_slowdown);\n    int mix_out = audout_queue.count > 0 || (audout_queue.primed && audout_queue.envelope > 0);\n    if(mix_out){\n      swr_aq_render(&audout_queue,out_pcm,SWR_AUDIO_FRAMES,g_opt_audio_slowdown);\n      if(!audout_queue.count && audout_queue.envelope <= 0){ audout_queue.primed = 0; audout_queue.waiting = 0; }\n    }\n    pm_unlock(&queue_lock);\n    if(mix_out){\n      for(unsigned i=0;i<SWR_AUDIO_FRAMES*2;i++){\n        float s = pcm[i] + out_pcm[i];\n        if(s > 1.f) s = 1.f; else if(s < -1.f) s = -1.f;\n        pcm[i] = s;\n      }\n    }\n    host_write(pcm,SWR_AUDIO_FRAMES);",
    ),
    (
        "  pm_lock(&queue_lock); swr_aq_free(&output_queue); pm_unlock(&queue_lock);",
        "  pm_lock(&queue_lock); swr_aq_free(&output_queue); swr_aq_free(&audout_queue); pm_unlock(&queue_lock);",
    ),
    (
        "  if(host_ready && swr_aq_init(&output_queue,48000)){",
        "  if(host_ready && swr_aq_init(&output_queue,48000) && swr_aq_init(&audout_queue,48000)){",
    ),
    (
        "void swr_audio_submit_at(const float* samples,unsigned frames,u64 sample_end){",
        "void swr_audout_submit_at(const float* samples,unsigned frames,u64 sample_end){\n  (void)sample_end;\n  if(!frames || frames>SWR_AUDIO_FRAMES || audio_stopping()) return;\n  if(!host_ready || !__atomic_load_n(&worker_running,__ATOMIC_ACQUIRE)) return;\n  unsigned done=0;\n  while(done<frames && !audio_stopping()){\n    pm_lock(&queue_lock);\n    if(audio_stopping()){ pm_unlock(&queue_lock); break; }\n    unsigned accepted=swr_aq_push(&audout_queue,samples+done*2,frames-done); pm_unlock(&queue_lock);\n    done+=accepted; if(done<frames) plat_sleep_ns(1000000);\n  }\n}\nvoid swr_audio_submit_at(const float* samples,unsigned frames,u64 sample_end){",
    ),
];

pub const AUDOUT_CALL_EDITS: &[(&str, &str)] = &[(
    "    swr_audio_submit_at(pcm,SWR_AUDIO_FRAMES,a->deadline);",
    "    { extern void swr_audout_submit_at(const float*,unsigned,u64); swr_audout_submit_at(pcm,SWR_AUDIO_FRAMES,a->deadline); }",
)];

// Emio's 25-minute finale anime (mv_anime.webm) is ~773 MiB, exceeding the
// pinned runtime's 300 MiB VP9 indexing cap and causing it to render black.
pub const VIDEO_EDITS: &[(&str, &str)] = &[(
    "if(len<64 || len>(300l<<20)){ fclose(f); return V; }",
    "if(len<64 || len>(1024l<<20)){ fclose(f); return V; }",
)];

// Inactive descriptors can contain a zero ID even while voice zero plays.
// They must not discard its partly consumed streaming buffers between updates.
pub const AUDIO_EDITS: &[(&str, &str)] = &[
    (
        "  int active=0;\n  for(u32 i=0;i<count;i++)",
        "  u8 in_use[NV]={0};\n  for(u32 i=0;i<count;i++){\n    const u8* vi=voices+i*stride; u32 id=rd32(vi);\n    if(vi[9] && id<NV) in_use[id]=1;\n  }\n  int active=0;\n  for(u32 i=0;i<count;i++)",
    ),
    (
        "if(id>=NV) continue; Voice* v=&a->v[id];",
        "if(id>=NV || (!vi[9] && in_use[id])) continue; Voice* v=&a->v[id];",
    ),
];

// Hooks against the pinned SwitchRecomp v190 Windows backend.
pub const INPUT_EDITS: &[(&str, &str)] = &[
    (
        "extern int g_opt_fps;",
        "#include \"tantei_input.h\"\nextern int g_opt_fps;",
    ),
    (
        "if(!strcmp(k,\"fullscreen\"))",
        "if(!strcmp(k,\"input\")) input_profile = !strcmp(v,\"touch\") ? INPUT_TOUCH : !strcmp(v,\"classic\") ? INPUT_CLASSIC : INPUT_DESKTOP;\n  else if(!strcmp(k,\"fullscreen\"))",
    ),
    (
        "static LRESULT CALLBACK wndproc(HWND h, UINT m, WPARAM w, LPARAM l){",
        "static LRESULT CALLBACK wndproc(HWND h, UINT m, WPARAM w, LPARAM l){\n  if(input_mouse(h,m,w,l)) return 0;",
    ),
    ("keys_held|=keymap(w);", "input_key(w, 1);"),
    (
        "if(w==VK_ESCAPE){ g_quit=1; return 0; }",
        r#"if(w==VK_ESCAPE){
      int hidden = g_fullscreen && input_profile==INPUT_CLASSIC;
      if(hidden) ShowCursor(TRUE);
      int answer = MessageBoxW(h, L"Quit this game? Unsaved progress will be lost.",
                               L"Quit game", MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING);
      if(hidden) ShowCursor(FALSE);
      if(answer==IDYES) g_quit=1;
      return 0;
    }"#,
    ),
    ("keys_held&=~keymap(w);", "input_key(w, 0);"),
    (
        "case WM_KILLFOCUS: keys_held=0;",
        "case WM_KILLFOCUS: input_reset();",
    ),
    (
        "u64 k=focused?keys_held:0,",
        "int mouse_lx=0, mouse_ly=0;\n  u64 k=input_poll(focused,&mouse_lx,&mouse_ly),",
    ),
    (
        "if(xget && focused){",
        "if(mouse_lx || mouse_ly){ lx=mouse_lx; ly=mouse_ly; }\n  if(xget && focused){",
    ),
    (
        "ShowCursor(FALSE); g_fullscreen=1;",
        "if(input_profile==INPUT_CLASSIC) ShowCursor(FALSE); g_fullscreen=1;",
    ),
    (
        "ShowCursor(TRUE); g_fullscreen=0;",
        "if(input_profile==INPUT_CLASSIC) ShowCursor(TRUE); g_fullscreen=0;",
    ),
    (
        "(g_fullscreen || (g_mouse_mode",
        "((g_fullscreen && input_profile==INPUT_CLASSIC) || (g_mouse_mode",
    ),
];

pub const MESSAGE_EDITS: &[(&str, &str)] = &[
    (
        "int logged; } RFile;",
        "int logged; u8* filtered; } RFile;\n#include \"tantei_furigana.h\"",
    ),
    (
        "if(!f->logged){ f->logged=1;",
        "if(!f->logged){ f->filtered = tantei_message_file(f, f->path + g_romdir_len); f->logged=1;",
    ),
    (
        "FILE* fp=rf_open(f->path);",
        "if(f->filtered){ memcpy(d, f->filtered + (off-f->off), n); } else {\n    FILE* fp=rf_open(f->path);",
    ),
    (
        "plat_pread(fp,d,n,off-f->off)<(int)n){ memset(d,0,n); }",
        "plat_pread(fp,d,n,off-f->off)<(int)n){ memset(d,0,n); } }",
    ),
];

// Use the same Switch language table for GetDesiredLanguage and GetLanguageCode.
// The games recognize the modern Chinese script tags (zh-Hans and zh-Hant).
pub const LANGUAGE_EDITS: &[(&str, &str)] = &[
    (
        "static int am_appfn(SvcObj* o, IpcCtx* c){",
        "static const char* current_language(void);\nstatic int am_appfn(SvcObj* o, IpcCtx* c){",
    ),
    (
        "static int set_disp(SvcObj* o, IpcCtx* c){\n  static const char* codes[]=",
        "static const char* const codes[]=",
    ),
    (
        r#""zh-Hant","pt-BR"};"#,
        r#""zh-Hant","pt-BR"};
static const char* current_language(void) {
  int i = g_opt_lang;
  if (i == 6) i = 15;
  if (i == 11) i = 16;
  return codes[i >= 0 && i < 18 ? i : 0];
}
static int set_disp(SvcObj* o, IpcCtx* c){"#,
    ),
    (
        r#"const char* l[]={"ja","en-US","fr","de","it","es","zh-CN","ko","nl","pt","ru","zh-TW","en-GB","fr-CA","es-419"};
      u64 v=0; const char* s=l[g_opt_lang%15];"#,
        "u64 v=0; const char* s=current_language();",
    ),
    (
        "const char* s=codes[g_opt_lang%18];",
        "const char* s=current_language();",
    ),
];

// Use DPI-matched big (taskbar/Alt-Tab) and small (titlebar) icons from RT_GROUP_ICON #1.
pub const ICON_EDITS: &[(&str, &str)] = &[
    (
        "  WNDCLASSA wc={0}; wc.style=CS_OWNDC; wc.lpfnWndProc=wndproc; wc.hInstance=hi; wc.hCursor=LoadCursor(NULL,IDC_ARROW);\n  wc.hIcon=LoadIcon(hi,MAKEINTRESOURCE(1)); if(!wc.hIcon) wc.hIcon=LoadIcon(NULL,IDI_APPLICATION);\n  wc.hbrBackground=(HBRUSH)GetStockObject(BLACK_BRUSH); wc.lpszClassName=\"SwitchRecompWnd\";\n  RegisterClassA(&wc);\n  RECT r={0,0,1280,720}; AdjustWindowRect(&r,WS_OVERLAPPEDWINDOW,FALSE);\n  g_hwnd=CreateWindowA(\"SwitchRecompWnd\",g_title,WS_OVERLAPPEDWINDOW|WS_VISIBLE,CW_USEDEFAULT,CW_USEDEFAULT,r.right-r.left,r.bottom-r.top,NULL,NULL,hi,NULL);",
        "  WNDCLASSEXA wc={sizeof(WNDCLASSEXA)}; wc.style=CS_OWNDC; wc.lpfnWndProc=wndproc; wc.hInstance=hi; wc.hCursor=LoadCursor(NULL,IDC_ARROW);\n  wc.hIcon=(HICON)LoadImageA(hi,MAKEINTRESOURCEA(1),IMAGE_ICON,GetSystemMetrics(SM_CXICON),GetSystemMetrics(SM_CYICON),LR_DEFAULTCOLOR);\n  if(!wc.hIcon) wc.hIcon=LoadIcon(NULL,IDI_APPLICATION);\n  wc.hIconSm=(HICON)LoadImageA(hi,MAKEINTRESOURCEA(1),IMAGE_ICON,GetSystemMetrics(SM_CXSMICON),GetSystemMetrics(SM_CYSMICON),LR_DEFAULTCOLOR);\n  if(!wc.hIconSm) wc.hIconSm=wc.hIcon;\n  wc.hbrBackground=(HBRUSH)GetStockObject(BLACK_BRUSH); wc.lpszClassName=\"SwitchRecompWnd\";\n  RegisterClassExA(&wc);\n  RECT r={0,0,1280,720}; AdjustWindowRect(&r,WS_OVERLAPPEDWINDOW,FALSE);\n  g_hwnd=CreateWindowA(\"SwitchRecompWnd\",g_title,WS_OVERLAPPEDWINDOW|WS_VISIBLE,CW_USEDEFAULT,CW_USEDEFAULT,r.right-r.left,r.bottom-r.top,NULL,NULL,hi,NULL);\n  SendMessageA(g_hwnd,WM_SETICON,ICON_BIG,(LPARAM)wc.hIcon);\n  SendMessageA(g_hwnd,WM_SETICON,ICON_SMALL,(LPARAM)wc.hIconSm);",
    ),
    (
        "  wc.hCursor=LoadCursor(NULL,IDC_ARROW); wc.hbrBackground=NULL; wc.lpszClassName=\"SwitchRecompControls\"; RegisterClassA(&wc);",
        "  wc.hIcon=(HICON)LoadImageA(hi,MAKEINTRESOURCEA(1),IMAGE_ICON,GetSystemMetrics(SM_CXSMICON),GetSystemMetrics(SM_CYSMICON),LR_DEFAULTCOLOR);\n  wc.hCursor=LoadCursor(NULL,IDC_ARROW); wc.hbrBackground=NULL; wc.lpszClassName=\"SwitchRecompControls\"; RegisterClassA(&wc);",
    ),
];
