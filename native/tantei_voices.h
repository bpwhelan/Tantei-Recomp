/* One lock per game DLL. The remakes' audio worker walks a vector of voice
   pointers while the main thread can erase a voice or reallocate the vector. */
#include <windows.h>

static INIT_ONCE voices_once = INIT_ONCE_STATIC_INIT;
static CRITICAL_SECTION voices_lock;

static BOOL CALLBACK voices_init(PINIT_ONCE once, void* arg, void** result) {
    (void)once; (void)arg; (void)result;
    InitializeCriticalSection(&voices_lock);
    return TRUE;
}

void tantei_voices_enter(int* held) {
    if (*held) return;
    InitOnceExecuteOnce(&voices_once, voices_init, NULL, NULL);
    EnterCriticalSection(&voices_lock);
    *held = 1;
}

void tantei_voices_leave(int* held) {
    if (!*held) return;
    *held = 0;
    LeaveCriticalSection(&voices_lock);
}
