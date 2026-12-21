/*
 * marker_dll.c - a tiny x64 DLL used to demonstrate remote DLL injection.
 *
 * When this DLL is loaded into a target process (via LoadLibraryW), DllMain
 * spawns a thread that writes MARKER_PATH. Because the code runs inside the
 * target process, the marker file proves the DLL actually executed there.
 *
 * Build (x64, to match a 64-bit target such as Spotify.exe):
 *   x86_64-w64-mingw32-gcc -shared -O2 -o marker.dll marker_dll.c ^
 *       -DMARKER_PATH=\"C:\\path\\to\\marker.txt\"
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>

#ifndef MARKER_PATH
#define MARKER_PATH NULL
#endif

static const char* marker_path(void) {
    const char* from_env = MARKER_PATH;
    if (from_env == NULL || from_env[0] == '\0') {
        from_env = getenv("NOVA_INJECT_MARKER");
    }
    if (from_env == NULL || from_env[0] == '\0') {
        from_env = getenv("TEMP");
        /* append "\nova_injected_marker.txt" */
        static char fallback[1024];
        if (from_env != NULL) {
            snprintf(fallback, sizeof(fallback), "%s\\nova_injected_marker.txt", from_env);
            return fallback;
        }
        return "nova_injected_marker.txt";
    }
    return from_env;
}

static DWORD WINAPI marker_thread(LPVOID param) {
    (void)param;
    const char* path = marker_path();
    HANDLE file = CreateFileA(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS,
                             FILE_ATTRIBUTE_NORMAL, NULL);
    if (file != INVALID_HANDLE_VALUE) {
        const char message[] = "marker_dll executed inside the target process\n";
        DWORD written = 0;
        WriteFile(file, message, sizeof(message) - 1, &written, NULL);
        CloseHandle(file);
    }
    return 0;
}

BOOL APIENTRY DllMain(HMODULE module, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(module);
        /* Do file I/O on a helper thread so we do not block the loader lock. */
        HANDLE thread = CreateThread(NULL, 0, marker_thread,
                                    (LPVOID)MARKER_PATH, 0, NULL);
        if (thread != NULL) {
            CloseHandle(thread);
        }
    }
    return TRUE;
}