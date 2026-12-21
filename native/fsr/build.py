"""Build the v190 Vulkan presentation object with the same ABI as its prebuilt renderer."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

here = Path(__file__).resolve().parent
runtime, cache, gcc = map(Path, sys.argv[1:])
source = runtime / "snxvk/src"
cache.mkdir(parents=True, exist_ok=True)


def dependency(name, url, digest):
    target = cache / name
    if target.is_file() and hashlib.sha256(target.read_bytes()).hexdigest() == digest:
        return target
    with tempfile.NamedTemporaryFile(dir=cache, delete=False) as f:
        tmp = Path(f.name)
    try:
        subprocess.run(["curl.exe", "-fsSL", "--retry", "3", "-o", tmp, url], check=True)
        if hashlib.sha256(tmp.read_bytes()).hexdigest() != digest:
            raise ValueError(f"Checksum mismatch for {name}")
        os.replace(tmp, target)
    finally:
        tmp.unlink(missing_ok=True)
    return target


raw = "https://raw.githubusercontent.com/"
amd = raw + "GPUOpen-Effects/FidelityFX-FSR/a21ffb8f6c13233ba336352bdff293894c706575/ffx-fsr/"
dependency("ffx_a.h", amd + "ffx_a.h", "f60e2722fcd13989523b9164d776ab382b3692791767f3bf8bb19967f763f3fb")
dependency("ffx_fsr1.h", amd + "ffx_fsr1.h", "93c3922362ea7fc99cbcc698ca30c98de4f8c246d1fbb0b09e015ddef38ce3a5")
dependency("volk.h", raw + "zeux/volk/54fc0d7a72887cbfc5b030d26897b2b40ac53fb8/volk.h",
           "458079eb76ba20ec5cb97bb696e82e94c6662b67dbbc5150cb13e691aeab7e06")
dependency("vk_mem_alloc.h", raw + "GPUOpen-LibrariesAndSDKs/VulkanMemoryAllocator/3aa921224c154a0d2c43912bc88e1c42ce1f7607/include/vk_mem_alloc.h",
           "8487b7995ad3b263eb73bc5b9a77d71aa69b6bef5d58a715c02d2663afd81f1a")
headers = dependency("vk.zip", "https://codeload.github.com/KhronosGroup/Vulkan-Headers/zip/refs/tags/v1.4.365",
                     "767d80b0c6506f90b85e1515eb5998299aecd0d16e3c5a373246efede770ac6f")
glslang = dependency("glsl.zip", "https://github.com/KhronosGroup/glslang/releases/download/16.7.0/glslang-16.7.0-windows-x86_64-release.zip",
                     "33ac52645145fe2f31f4d7bd451d9b5b8843a38d43efb8945aab49cc9fe28ae1")
with zipfile.ZipFile(headers) as z:
    for entry in z.namelist():
        if entry.startswith("Vulkan-Headers-1.4.365/include/"):
            z.extract(entry, here)
with zipfile.ZipFile(glslang) as z:
    compiler = z.extract("bin/glslang.exe", here)


env = os.environ.copy()
env["PATH"] = str(gcc.resolve().parent) + os.pathsep + env.get("PATH", "")


def run(*args):
    subprocess.run(args, cwd=here, env=env, check=True)


for mode in ("easu", "rcas"):
    run(compiler, "-V", "--target-env", "vulkan1.1", "-g0", "-x", "-I" + str(cache),
        "-D" + mode.upper(), "-o", mode + ".inc", "present.comp")

run(gcc, "-O2", source / "tools/settingsgen/settingsgen.c", "-o", "settingsgen.exe")
run(here / "settingsgen.exe", "--out", here, source / "nx/runtime/settings.txt")
run(gcc, "-std=gnu2x", "-O2", "-fno-strict-aliasing", "-DVK_NO_PROTOTYPES", "-DVK_USE_PLATFORM_WIN32_KHR",
    "-I", here, "-I", source, "-I", source / "nx", "-I", cache, "-I", here / "Vulkan-Headers-1.4.365/include",
    "-I", runtime, "-c", source / "nx/gpu/vk/renderer.c", "-o", "renderer.o")

# v190 ships one combined object with snxv_ prefixed globals. Bind our copy of
# renderer.c to those same globals, keeping its new dispatch table distinct.
nm = gcc.with_name("x86_64-w64-mingw32-nm.exe")
listing = subprocess.check_output([nm, "-g", "--defined-only", runtime / "snxvk/libsnxvk.a"], text=True, env=env)
renames = {name[5:]: name for name in listing.split() if name.startswith("snxv_")}
renames["g_opt_vsync"] = "snxvk_opt_vsync"
(here / "symbols.txt").write_text("".join(f"{k} {v}\n" for k, v in renames.items()), encoding="ascii")
run(gcc.with_name("x86_64-w64-mingw32-objcopy.exe"), "--redefine-syms=symbols.txt",
    "renderer.o", runtime / "tantei_present.o")
