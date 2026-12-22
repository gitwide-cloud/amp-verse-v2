"""Read icon resources as data without starting either executable."""
import ctypes as c
from pathlib import Path
import sys

kernel = c.WinDLL("kernel32", use_last_error=True)
load = kernel.LoadLibraryExW
load.argtypes = [c.c_wchar_p, c.c_void_p, c.c_uint]
load.restype = c.c_void_p
find = kernel.FindResourceW
find.argtypes = [c.c_void_p, c.c_void_p, c.c_void_p]
find.restype = c.c_void_p
resource = kernel.LoadResource
resource.argtypes = [c.c_void_p, c.c_void_p]
resource.restype = c.c_void_p
lock = kernel.LockResource
lock.argtypes = [c.c_void_p]
lock.restype = c.c_void_p
kernel.FreeLibrary.argtypes = [c.c_void_p]

for name in sys.argv[1:]:
    module = load(str(Path(name).resolve()), None, 2)  # LOAD_LIBRARY_AS_DATAFILE
    if not module:
        raise c.WinError(c.get_last_error())
    try:
        group = find(module, 32512, 14)  # default icon ID, RT_GROUP_ICON
        data = group and resource(module, group)
        ptr = data and lock(data)
        if not ptr or c.string_at(ptr, 6) != bytes([0, 0, 1, 0, 10, 0]):
            raise SystemExit(f"{name} must contain ten AV icon sizes")
        print(f"{name} has ten AV icon sizes")
    finally:
        kernel.FreeLibrary(module)
