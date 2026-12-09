"""Identify owned macOS processes, guard their OS-accounted physical footprint, and read each owned
child's exact whole-process peak memory from the kernel when it exits."""

from contextlib import nullcontext
import ctypes
import json
import os
from pathlib import Path
import subprocess
import sys
import time


class RusageInfo(ctypes.Structure):
    """The RUSAGE_INFO_V4 layout from the macOS sys/resource.h SDK. Each earlier version is a prefix."""

    _fields_ = [('uuid', ctypes.c_uint8 * 16)] + [
        (name, ctypes.c_uint64) for name in (
            'user_time', 'system_time', 'pkg_idle_wkups', 'interrupt_wkups',
            'pageins', 'wired_size', 'resident_size', 'phys_footprint',
            'proc_start_abstime', 'proc_exit_abstime',
            'child_user_time', 'child_system_time', 'child_pkg_idle_wkups',
            'child_interrupt_wkups', 'child_pageins', 'child_elapsed_abstime',
            'diskio_bytesread', 'diskio_byteswritten',
            'cpu_time_qos_default', 'cpu_time_qos_maintenance', 'cpu_time_qos_background',
            'cpu_time_qos_utility', 'cpu_time_qos_legacy', 'cpu_time_qos_user_initiated',
            'cpu_time_qos_user_interactive', 'billed_system_time', 'serviced_system_time',
            'logical_writes', 'lifetime_max_phys_footprint', 'instructions', 'cycles',
            'billed_energy', 'serviced_energy', 'interval_max_phys_footprint', 'runnable_time')]


RUSAGE_INFO_V4 = 4


class MemoryCounters(ctypes.Structure):
    """PROCESS_MEMORY_COUNTERS from the Windows psapi.h SDK."""

    _fields_ = [('cb', ctypes.c_uint32), ('page_fault_count', ctypes.c_uint32)] + [
        (name, ctypes.c_size_t) for name in (
            'peak_working_set_size', 'working_set_size', 'quota_peak_paged_pool_usage',
            'quota_paged_pool_usage', 'quota_peak_non_paged_pool_usage',
            'quota_non_paged_pool_usage', 'pagefile_usage', 'peak_pagefile_usage')]


# What each host's exact peak measures. They are different kinds of memory, so a peak is compared only
# with peaks from the same host.
MACOS_PEAK = 'macOS lifetime maximum physical footprint (proc_pid_rusage RUSAGE_INFO_V4)'
WINDOWS_PEAK = 'Windows peak commit charge (GetProcessMemoryInfo PeakPagefileUsage)'
LINUX_PEAK = ('Linux peak resident set, the VmHWM counter of /proc/<pid>/status, as wait4 reports it '
              'at exit, with any children the process reaped')
# Public winnt.h access rights.
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
PROCESS_VM_READ = 0x0010
POLL_SECONDS = .1


class MemoryGuardExceeded(RuntimeError):
    """A sampled operational limit stopped an owned child, not an assertion pass."""

    def __init__(self, pid, observed, limit):
        self.pid, self.observed, self.limit = pid, observed, limit
        super().__init__(f'owned test process exceeded physical-footprint limit '
                         f'({observed} > {limit} bytes); killed PID {pid}')


def usage_reader():
    """Read the stable macOS process usage record, including its birth identity."""
    if sys.platform != 'darwin':
        raise RuntimeError('physical-footprint guards require macOS')
    library = ctypes.CDLL('/usr/lib/libproc.dylib', use_errno=True)
    read = library.proc_pid_rusage
    read.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
    read.restype = ctypes.c_int

    def sample(pid):
        usage = RusageInfo()
        if read(pid, RUSAGE_INFO_V4, ctypes.byref(usage)):
            error = ctypes.get_errno()
            raise OSError(error, os.strerror(error))
        return usage

    return sample


def footprint_reader():
    read = usage_reader()
    return lambda pid: read(pid).phys_footprint


class ProcessStartTime(ctypes.Structure):
    """The 64-bit Darwin timeval in the public extern_proc start-time union."""

    _fields_ = [('seconds', ctypes.c_int64), ('microseconds', ctypes.c_int32)]


class ProcessIdentity(ctypes.Structure):
    """Public macOS sys/proc.h extern_proc prefix, first in sysctl kinfo_proc."""

    # Apple's public 64-bit SDK ABI: sys/proc.h extern_proc and sys/sysctl.h kinfo_proc.
    # https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/proc.h
    _fields_ = [('start', ProcessStartTime), ('vmspace', ctypes.c_uint64),
                ('sigacts', ctypes.c_uint64), ('flags', ctypes.c_int32),
                ('status', ctypes.c_uint8), ('pid', ctypes.c_int32)]


def birth_reader():
    """Read public process start metadata without privileged task-resource access."""
    if sys.platform != 'darwin' or ctypes.sizeof(ctypes.c_void_p) != 8:
        raise RuntimeError('process birth identities require 64-bit macOS')
    library = ctypes.CDLL('/usr/lib/libSystem.B.dylib', use_errno=True)
    read = library.sysctl
    read.argtypes = [ctypes.POINTER(ctypes.c_int), ctypes.c_uint, ctypes.c_void_p,
                     ctypes.POINTER(ctypes.c_size_t), ctypes.c_void_p, ctypes.c_size_t]
    read.restype = ctypes.c_int

    def birth(pid):
        if type(pid) is not int or not 0 < pid <= 0x7fffffff:
            raise ValueError('process identity needs a positive pid_t')
        # Public sys/sysctl.h: CTL_KERN=1, KERN_PROC=14, KERN_PROC_PID=1.
        # The SDK's 64-bit extern_proc prefix is 48 bytes; full kinfo size is queried.
        name = (ctypes.c_int * 4)(1, 14, 1, pid)
        size = ctypes.c_size_t()

        def query(buffer):
            ctypes.set_errno(0)
            if read(name, 4, buffer, ctypes.byref(size), None, 0):
                error = ctypes.get_errno()
                raise OSError(error, f'process identity for PID {pid}: {os.strerror(error)}')

        query(None)
        if size.value == 0:
            raise ProcessLookupError(pid)
        minimum = ctypes.sizeof(ProcessIdentity)
        if not minimum <= size.value <= 65536:
            raise RuntimeError('process identity returned an invalid kinfo size')
        capacity = size.value
        buffer = ctypes.create_string_buffer(capacity)
        query(buffer)
        if size.value == 0:
            raise ProcessLookupError(pid)
        if not minimum <= size.value <= capacity:
            raise RuntimeError('process identity returned a short or oversized kinfo record')
        info = ProcessIdentity.from_buffer_copy(buffer)
        if info.pid != pid:
            raise RuntimeError('process identity returned a different PID')
        if info.status == 5:  # Public sys/proc.h SZOMB: awaiting collection by parent.
            raise ProcessLookupError(pid)
        if info.start.seconds <= 0 or not 0 <= info.start.microseconds < 1000000:
            raise RuntimeError('process identity returned an invalid start time')
        return info.start.seconds * 1000000 + info.start.microseconds

    return birth


def windows_peak(pid):
    """Read an owned Windows child's peak commit and working set. They stay readable after it exits
    while its parent holds a handle, as subprocess does until the Popen object goes."""
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.OpenProcess.argtypes = [ctypes.c_uint32, ctypes.c_int, ctypes.c_uint32]
    kernel.OpenProcess.restype = ctypes.c_void_p
    kernel.K32GetProcessMemoryInfo.argtypes = [ctypes.c_void_p, ctypes.POINTER(MemoryCounters), ctypes.c_uint32]
    kernel.K32GetProcessMemoryInfo.restype = ctypes.c_int
    kernel.CloseHandle.argtypes = [ctypes.c_void_p]
    handle = kernel.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
    if not handle:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        counters = MemoryCounters(cb=ctypes.sizeof(MemoryCounters))
        if not kernel.K32GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            raise ctypes.WinError(ctypes.get_last_error())
    finally:
        kernel.CloseHandle(handle)
    return {'metric': WINDOWS_PEAK, 'bytes': counters.peak_pagefile_usage,
            'peak_working_set_bytes': counters.peak_working_set_size}


def reap_with_peak(process):
    """Reap an owned child that has exited and return the kernel's exact peak for its whole life, or
    None while it runs. The record names the metric, which differs by host."""
    if sys.platform == 'darwin':
        if os.waitid(os.P_PID, process.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is None:
            return None
        # Until it is reaped, an exited child keeps its final usage record.
        peak = {'metric': MACOS_PEAK, 'bytes': usage_reader()(process.pid).lifetime_max_phys_footprint}
        process.wait()
        return peak
    if sys.platform == 'win32':
        return None if process.poll() is None else windows_peak(process.pid)
    pid, status, usage = os.wait4(process.pid, os.WNOHANG)
    if pid == 0:
        return None
    process.returncode = os.waitstatus_to_exitcode(status)
    return {'metric': LINUX_PEAK, 'bytes': usage.ru_maxrss * 1024}


def wait_measured(process, timeout, *, limit_bytes=None, samples=None, reader=None, on_poll=None):
    """Wait for an owned child and return its exit status and exact whole-process peak. With
    `limit_bytes`, also sample its macOS physical footprint into `samples` and stop it above that
    limit: a sampled operational threshold, not a guaranteed ceiling."""
    if limit_bytes is not None and limit_bytes <= 0:
        raise ValueError('physical-footprint limit must be positive')
    read = None if limit_bytes is None else reader or footprint_reader()
    deadline = time.monotonic() + timeout
    with nullcontext() if read is None else Path(samples).open('x') as stream:
        while (peak := reap_with_peak(process)) is None:
            if on_poll is not None:
                on_poll()
            if read is not None:
                try:
                    observed = read(process.pid)
                except OSError:
                    if (peak := reap_with_peak(process)) is not None:
                        break
                    raise
                exceeded = observed > limit_bytes
                stream.write(json.dumps({'monotonic_ns': time.monotonic_ns(),
                                         'pid': process.pid, 'physical_footprint_bytes': observed,
                                         'limit_bytes': limit_bytes, 'limit_exceeded': exceeded}) + '\n')
                stream.flush()
                if exceeded:
                    process.kill()
                    process.wait()
                    raise MemoryGuardExceeded(process.pid, observed, limit_bytes)
            if time.monotonic() >= deadline:
                raise subprocess.TimeoutExpired(process.args, timeout)
            time.sleep(POLL_SECONDS)
    return process.returncode, peak


class Completed(subprocess.CompletedProcess):
    """A finished child, with its exact whole-process peak when its memory was guarded."""

    def __init__(self, args, returncode, stdout, stderr, peak=None):
        super().__init__(args, returncode, stdout, stderr)
        self.peak = peak


def run_captured(command, *, limit_bytes=None, samples=None, timeout=600, env=None,
                 on_started=None, before_start=None, on_poll=None):
    """Capture a child with optional environment, owned-PID notification and memory guard."""
    if on_poll is not None and limit_bytes is None:
        raise ValueError('a polled correctness child requires an explicit memory guard')
    if limit_bytes is None:
        if before_start is not None:
            before_start()
        if on_started is None:
            return subprocess.run(command, capture_output=True, text=True, timeout=timeout, env=env)
        process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
        try:
            on_started(process.pid)
            output, errors = process.communicate(timeout=timeout)
            return subprocess.CompletedProcess(command, process.returncode, output, errors)
        finally:
            if process.poll() is None:
                process.kill()
            process.wait()
    if limit_bytes <= 0:
        raise ValueError('physical-footprint limit must be positive')
    # Files keep partial renderer evidence when the guard aborts a large run.
    output_path, error_path = Path(samples).with_suffix('.stdout'), Path(samples).with_suffix('.stderr')
    with output_path.open('x') as output, error_path.open('x') as errors:
        if before_start is not None:
            before_start()
        process = subprocess.Popen(command, stdout=output, stderr=errors, env=env)
        try:
            if on_started is not None:
                on_started(process.pid)
            returncode, peak = wait_measured(process, timeout, limit_bytes=limit_bytes, samples=samples,
                                             on_poll=on_poll)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
    return Completed(command, returncode, output_path.read_text(), error_path.read_text(), peak)
