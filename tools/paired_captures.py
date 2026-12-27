"""Run independent wire captures in order on Windows, concurrently where lab.free_port locks ports."""
from concurrent.futures import ThreadPoolExecutor, as_completed
import os
import sys
import threading


class Captures:
    """One pair owns its child processes through shutdown, including restarts and packet decoders."""

    def __init__(self):
        self.lock = threading.Lock()
        self.processes = []
        self.cancelled = False

    def track(self, process):
        with self.lock:
            if not self.cancelled:
                self.processes.append(process)
                return
        # A start already in progress when the other side failed.
        process.kill()
        process.wait()

    def cancel(self):
        with self.lock:
            self.cancelled = True
            processes = self.processes.copy()
        for process in processes:
            if process.poll() is None:
                process.kill()
        for process in processes:
            process.wait()


def capture_all(cases, capture):
    """Report either failure immediately, while keeping successful results in declaration order."""
    captures = Captures()
    # Have parity_shim exec the live JVM, even for the dragon client and codec
    # with non-piped stdin. Keep every child in the parity runner's process group.
    previous = os.environ.get('PARITY_JAVA_CACHE')
    os.environ['PARITY_JAVA_CACHE'] = '0'
    try:
        if os.name == 'nt' or len(cases) == 1:
            try:
                return [capture(case, captures) for case in cases]
            except BaseException:
                captures.cancel()
                raise
        with ThreadPoolExecutor(max_workers=2) as pool:
            try:
                runs = [pool.submit(capture, case, captures) for case in cases]
                for future in as_completed(runs):
                    future.result()
                return [future.result() for future in runs]
            except BaseException:
                captures.cancel()  # Before joining workers, also on SIGINT.
                raise
    finally:
        if previous is None:
            del os.environ['PARITY_JAVA_CACHE']
        else:
            os.environ['PARITY_JAVA_CACHE'] = previous


def stop_server(server):
    """Require a clean shutdown before reading a save or accepting a capture."""
    failure = sys.exception()
    try:
        early = server.process.poll()
        if failure is not None and early is None:
            server.process.kill()
        server.stop()
        server.process.stdin.close()
        if not server.reader.is_alive():
            server.process.stdout.close()
        if early is not None:
            raise AssertionError(f'{server.log_path}: server exited before stop ({early})')
        if server.process.returncode != 0:
            raise AssertionError(f'{server.log_path}: server shutdown failed ({server.process.returncode})')
    except Exception as error:
        if failure is None:
            raise
        failure.add_note(f'Server cleanup: {error}')
