"""Import first in a check started by user.ps1: Windows passes on the environment of the administrator."""
import os, win32api, win32con, win32profile, win32security

_token = win32security.OpenProcessToken(win32api.GetCurrentProcess(), win32con.TOKEN_ALL_ACCESS)
_mine = win32profile.CreateEnvironmentBlock(_token, False)
_path = os.environ["PATH"]
os.environ.clear()
os.environ.update(_mine)
os.environ["PATH"] = _path + ";" + _mine.get("PATH", "")
os.environ["PYTHONUTF8"] = "1"
