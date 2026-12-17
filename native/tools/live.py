"""A picture of the Dispatch that runs now: python tools/live.py name"""
import sys,subprocess,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import drive
p=int(subprocess.run(['powershell','-NoProfile','-Command','(Get-Process Dispatch | ? { $_.Path -like "*dispatch-desktop\\Dispatch.exe" }).Id'],capture_output=True,text=True).stdout.split()[0])
im=drive.grab(drive.window_of(p)); im.save(f'shots/{sys.argv[1]}.png'); print(p,im.size)
