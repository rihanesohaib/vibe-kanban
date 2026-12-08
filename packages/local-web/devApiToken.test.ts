import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { readDevApiToken } from './devApiToken.ts';

describe('readDevApiToken', { concurrency: false }, () => {
  it('prefers a trimmed env token and does not read the file', () => {
    let reads = 0;
    const token = readDevApiToken('  from-env \n', () => {
      reads += 1;
      return 'from-file';
    });
    assert.equal(token, 'from-env');
    assert.equal(reads, 0);
  });

  it('falls through to the file when the env value is blank', () => {
    for (const envValue of [undefined, '', ' \n\t ']) {
      const token = readDevApiToken(envValue, () => ' from-file\n');
      assert.equal(token, 'from-file');
    }
  });

  it('returns undefined for an empty or whitespace-only file', () => {
    for (const fileText of ['', ' \n', '\t']) {
      assert.equal(
        readDevApiToken(undefined, () => fileText),
        undefined
      );
    }
  });

  it('returns undefined when the token file cannot be read', () => {
    assert.equal(
      readDevApiToken(undefined, () => {
        throw new Error('ENOENT');
      }),
      undefined
    );
  });
});
