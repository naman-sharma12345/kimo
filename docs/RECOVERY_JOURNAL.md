# Verified crash recovery generations

The existing periodic snapshot mode remains the default and continues to
produce ordinary .kimo files. Its interval is a throttle, not a guaranteed
last-edit durability deadline. Use journal mode for that requirement:

    set_autosave {"enabled":true,"mode":"journal","dir":"...","keep":20,"history_steps":20}

Journal mode synchronously commits an initial generation and a new immutable
generation after each successful editing transaction, including undo, redo,
checkpoint changes, and successful manual saves where the media base may
change. A batch commits its final state once, not each intermediate step.
An expectation-gated tool publishes only after its final predicate verdict:
rollback restores the prior history and no tentative generation is published.
Dry-run transactions do not commit. The interval_s option applies only to
periodic snapshot mode.

Each acknowledged editing response includes an autosave status. durable:true
means the record was streamed, checksummed, file-flushed and atomically
published without overwriting a previous generation. Directory metadata
is additionally synced on Unix (directory_synced:true). On Windows the
record is flushed and published as a whole on supported local filesystems;
directory metadata flushing is not claimed. Journaling requires a
filesystem supporting atomic hard links (for example local NTFS and ext4).
Unsupported filesystems produce an explicit durability failure, not a
weaker unreported write. Arbitrary storage-hardware failures and filesystems
that ignore flushes are outside the contract.

A single .kimojournal file includes the project, bounded recent undo and
redo entries with their labels, all retained named checkpoints, creation
provenance, the exact saved ID counter, and the original media resolution
base of every snapshot. It carries the highest supported project-reader
schema necessary for the current OR any retained historical snapshot.
These records have a separate versioned envelope; they do not change normal
project schema or ordinary saved .kimo bytes. Integrity is SHA-256 and a
verified byte count (corruption detection, not an authenticity signature).

Use list_autosaves to inspect the session-stream IDs, generation numbers,
paths and last write error. recover_autosave can load an exact path (even a
renamed backup) or select a session stream by stream_id. Default recovery
chooses the latest stream and then its highest generation, skipping damaged
records only within that stream. It reports skipped generations and their
errors. It never silently restores a different editor's project. An
explicitly selected invalid record fails. Restored journal history is
exactly the retained history, not an additional undo for the recovery
itself. Recovery restores each snapshot's original media base, not the
autosave folder.

Retention is per session stream. A successful publication prunes only the
older records belonging to that stream; retention failures leave extra
records rather than risking the latest generation. Partial drafts are
ignored. Other editor sessions and legacy files in the chosen folder are
not deleted. Journal files on Unix are created owner-readable/writable only.

If storage fails after an edit, the edit is still successfully committed
in the live engine. The result contains autosave.durable:false and an
error; do not retry the edit, which would duplicate it. Repair the recovery
destination or reduce history_steps, then call flush_autosave to commit
the existing state. The last good record remains selectable. Journal record
sizes and recovery allocations are bounded by host and session memory
budgets; very large projects may need fewer retained history steps.
Source-viewer marks and volatile decode/render caches are not persisted.

The regression suite kills a separate editor process after acknowledged
journal commits, restores its last edit and undo/redo/checkpoint history in
a new session, verifies original relative media addressing, checks
multi-session retention, damaged latest-record fallback, failed writes
followed by manual flush, and a link-bearing schema requirement present only
in the redo stack.

The retained journal disk budget is configurable with disk_limit_mb (default
512 MiB per stream). Publication precedes pruning, so a commit can need one
additional generation of transient space. A record larger than the entire
stream budget is rejected as a durability failure. Retention failures are
reported, and retained_disk_bytes/disk_budget_exceeded describe the result;
other sessions are never deleted. Cancellation is checked during streaming
I/O and immediately before publication.
