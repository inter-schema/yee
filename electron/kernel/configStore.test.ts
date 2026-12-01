import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { KernelConfigStore } from './configStore';

test('corrupt plugins config is backed up to .broken and not overwritten on startup', async () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'agy-config-store-'));
  try {
    const configFilePath = path.join(tmpDir, 'agy-desk-plugins.json');
    const legacySettingsPath = path.join(tmpDir, 'agy-desk-settings.json');
    const corruptRaw = '{ "schemaVersion": 1, "broken": ';
    fs.writeFileSync(configFilePath, corruptRaw, 'utf8');

    const store = new KernelConfigStore({ configFilePath, legacySettingsPath });
    await new Promise((r) => setTimeout(r, 50));

    // In-memory defaults are served safely
    assert.equal(store.getDocument().schemaVersion, 1);
    assert.deepEqual(store.getDocument().plugins, {});

    // Corrupt original is preserved at .broken and original file is NOT silently overwritten
    const brokenPath = `${configFilePath}.broken`;
    assert.equal(fs.existsSync(brokenPath), true);
    assert.equal(fs.readFileSync(brokenPath, 'utf8'), corruptRaw);
    assert.equal(fs.readFileSync(configFilePath, 'utf8'), corruptRaw);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});
