"""Run a proof in an owned process tree, never killing other engine sessions."""
from __future__ import annotations

import os
import signal
import subprocess
import sys
import time


def _windows_job(process):
    """Assign the proof to a kill-on-close Windows Job Object.

    The parent proof must not depend on a process-wide name-based kill. A job
    also follows descendants of the assigned process, so timeout cleanup stays
    scoped even when a child outlives the proof launcher. Fail if the host won't
    allow assignment rather than pretending cleanup is guaranteed.
    """
    import ctypes
    from ctypes import wintypes

    class Basic(ctypes.Structure):
        _fields_ = [
            ("PerProcessUserTimeLimit", ctypes.c_int64),
            ("PerJobUserTimeLimit", ctypes.c_int64),
            ("LimitFlags", wintypes.DWORD),
            ("MinimumWorkingSetSize", ctypes.c_size_t),
            ("MaximumWorkingSetSize", ctypes.c_size_t),
            ("ActiveProcessLimit", wintypes.DWORD),
            ("Affinity", ctypes.c_size_t),
            ("PriorityClass", wintypes.DWORD),
            ("SchedulingClass", wintypes.DWORD),
        ]

    class IoCounters(ctypes.Structure):
        _fields_ = [(name, ctypes.c_uint64) for name in (
            "ReadOperationCount", "WriteOperationCount", "OtherOperationCount",
            "ReadTransferCount", "WriteTransferCount", "OtherTransferCount",
        )]

    class Extended(ctypes.Structure):
        _fields_ = [
            ("BasicLimitInformation", Basic), ("IoInfo", IoCounters),
            ("ProcessMemoryLimit", ctypes.c_size_t), ("JobMemoryLimit", ctypes.c_size_t),
            ("PeakProcessMemoryUsed", ctypes.c_size_t), ("PeakJobMemoryUsed", ctypes.c_size_t),
        ]

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
    kernel.CreateJobObjectW.restype = wintypes.HANDLE
    kernel.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
    kernel.SetInformationJobObject.restype = wintypes.BOOL
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    kernel.AssignProcessToJobObject.restype = wintypes.BOOL
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel.CloseHandle.restype = wintypes.BOOL

    job = kernel.CreateJobObjectW(None, None)
    if not job:
        raise ctypes.WinError(ctypes.get_last_error())
    ph = None
    try:
        info = Extended()
        info.BasicLimitInformation.LimitFlags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if not kernel.SetInformationJobObject(job, 9, ctypes.byref(info), ctypes.sizeof(info)):
            raise ctypes.WinError(ctypes.get_last_error())
        # PROCESS_SET_QUOTA | PROCESS_TERMINATE, required for job assignment.
        ph = kernel.OpenProcess(0x0100 | 0x0001, False, process.pid)
        if not ph or not kernel.AssignProcessToJobObject(job, ph):
            raise ctypes.WinError(ctypes.get_last_error())
    except BaseException:
        kernel.CloseHandle(job)
        raise
    finally:
        if ph:
            kernel.CloseHandle(ph)
    return lambda: kernel.CloseHandle(job)


def run_owned(cmd, *, timeout, env):
    """Return (exit code, combined output, seconds), with 124 on a timeout."""
    start = time.monotonic()
    windows = os.name == "nt"
    # A Windows bootstrap waits for the parent to assign its Job before the
    # actual proof can spawn any descendants. No process-name matching.
    if windows:
        bootstrap = (
            "import sys,subprocess; "
            "assert sys.stdin.buffer.read(1) == b'1'; "
            "sys.exit(subprocess.call(sys.argv[1:], stdin=subprocess.DEVNULL))"
        )
        launch_cmd = [sys.executable, "-I", "-c", bootstrap, *cmd]
        launch_options = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP, "stdin": subprocess.PIPE}
    else:
        launch_cmd = cmd
        launch_options = {"start_new_session": True}
    try:
        process = subprocess.Popen(
            launch_cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env, **launch_options,
        )
    except OSError as exc:
        return 125, f"could not launch owned proof: {exc}", time.monotonic() - start
    close_job = None

    def terminate():
        nonlocal close_job
        if windows:
            if close_job is not None:
                close_job()
                close_job = None
            elif process.poll() is None:
                # Assignment failed. Only kill the explicitly owned process;
                # no system-wide or name-based process termination.
                process.kill()
        else:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    try:
        if windows:
            try:
                close_job = _windows_job(process)
                assert process.stdin is not None
                process.stdin.write(b"1")
                process.stdin.close()
                process.stdin = None
            except (OSError, BrokenPipeError) as exc:
                terminate()
                process.wait(timeout=5)
                return 125, f"could not assign proof to owned Windows job: {exc}", time.monotonic() - start
        try:
            output, _ = process.communicate(timeout=timeout)
            code = process.returncode
        except subprocess.TimeoutExpired as exc:
            terminate()
            try:
                output, _ = process.communicate(timeout=5)
            except subprocess.TimeoutExpired:
                # An out-of-tree process could have inherited a pipe; don't hang
                # or broaden the termination scope to solve it.
                output = exc.output or b""
                if process.stdout:
                    process.stdout.close()
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=5)
            code = 124
            output += b"\nproof timed out; terminated owned process tree\n"
        return code, output.decode("utf-8", errors="replace"), time.monotonic() - start
    except BaseException:
        terminate()
        if process.poll() is None:
            process.wait(timeout=5)
        raise
    finally:
        # Windows Job Objects also clean up descendants that survive a normal
        # launcher exit. On POSIX, a normal proof owns its own process cleanup.
        if close_job is not None:
            close_job()
        if process.stdout:
            process.stdout.close()
        if process.stdin:
            process.stdin.close()
