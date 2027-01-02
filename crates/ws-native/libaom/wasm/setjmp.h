// For the build for the web, in place of the one of the WASI SDK, which needs the
// exceptions of WebAssembly. libaom jumps only to give up on a picture. Here that
// ends the instance, and the JPEG goes out.
#pragma once
typedef int jmp_buf[1];
#define setjmp(at) ((void)(at), 0)
#define longjmp(at, value) __builtin_trap()
