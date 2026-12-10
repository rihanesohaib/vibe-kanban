import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { ExecutionProcessStatus, type ExecutionProcess } from 'shared/types';

import { getRunOutcome } from './runOutcome.ts';

function ended(
  status: ExecutionProcessStatus,
  exitCode: number | bigint | null
): Pick<ExecutionProcess, 'status' | 'exit_code'> {
  return {
    status,
    // The type says bigint. JSON from the API arrives as a number.
    exit_code: exitCode as ExecutionProcess['exit_code'],
  };
}

describe('getRunOutcome', () => {
  it('returns null when there is no process', () => {
    assert.equal(getRunOutcome(null), null);
    assert.equal(getRunOutcome(undefined), null);
  });

  it('returns null while a run is going or after it finishes normally', () => {
    assert.equal(
      getRunOutcome(ended(ExecutionProcessStatus.running, null)),
      null
    );
    assert.equal(
      getRunOutcome(ended(ExecutionProcessStatus.completed, 0)),
      null
    );
    assert.equal(
      getRunOutcome(ended(ExecutionProcessStatus.completed, null)),
      null
    );
  });

  it('treats killed as a user stop, even when an exit code is recorded', () => {
    assert.deepEqual(
      getRunOutcome(ended(ExecutionProcessStatus.killed, null)),
      { kind: 'stopped' }
    );
    assert.deepEqual(getRunOutcome(ended(ExecutionProcessStatus.killed, 1)), {
      kind: 'stopped',
    });
    assert.deepEqual(getRunOutcome(ended(ExecutionProcessStatus.killed, 143)), {
      kind: 'stopped',
    });
  });

  it('treats a missing, unknown, or signal exit as an interruption', () => {
    const interrupted = { kind: 'interrupted' };

    assert.deepEqual(
      getRunOutcome(ended(ExecutionProcessStatus.failed, null)),
      interrupted
    );
    assert.deepEqual(
      getRunOutcome(ended(ExecutionProcessStatus.failed, -1)),
      interrupted
    );
    // 128 + signal. 129 is the first, 137 is SIGKILL, 143 is SIGTERM,
    // 159 is the last in range. Bigint is the typed form of the same codes.
    for (const code of [129, 137, 143, 159, 143n]) {
      assert.deepEqual(
        getRunOutcome(ended(ExecutionProcessStatus.failed, code)),
        interrupted,
        `exit ${code} should be interrupted`
      );
    }
  });

  it('does not treat the signal-range edges or other negatives as signals', () => {
    assert.deepEqual(getRunOutcome(ended(ExecutionProcessStatus.failed, 128)), {
      kind: 'failed',
      exitCode: 128,
    });
    assert.deepEqual(getRunOutcome(ended(ExecutionProcessStatus.failed, 160)), {
      kind: 'failed',
      exitCode: 160,
    });
    assert.deepEqual(getRunOutcome(ended(ExecutionProcessStatus.failed, -2)), {
      kind: 'failed',
      exitCode: -2,
    });
  });

  it('reports a real exit, including zero stored on a failed status', () => {
    assert.deepEqual(getRunOutcome(ended(ExecutionProcessStatus.failed, 1)), {
      kind: 'failed',
      exitCode: 1,
    });
    assert.deepEqual(getRunOutcome(ended(ExecutionProcessStatus.failed, 1n)), {
      kind: 'failed',
      exitCode: 1,
    });
    assert.deepEqual(getRunOutcome(ended(ExecutionProcessStatus.failed, 0)), {
      kind: 'failed',
      exitCode: 0,
    });
  });
});
