import { useId, useRef, useLayoutEffect, useState } from 'react';
import { useEditorLabels } from './editorLabels';
import type { Tr } from '../lib/tools';
const prefix = 'docupilot.profile.';
function savedNames() {
  try {
    return Object.keys(localStorage)
      .filter((key) => key.startsWith(prefix))
      .map((key) => key.slice(prefix.length))
      .sort();
  } catch {
    return [];
  }
}
const encode = (x: Uint8Array) => Array.from(x);
async function derive(password: string, salt: Uint8Array<ArrayBuffer>) {
  const material = await crypto.subtle.importKey('raw', new TextEncoder().encode(password), 'PBKDF2', false, [
    'deriveKey',
  ]);
  return crypto.subtle.deriveKey(
    { name: 'PBKDF2', hash: 'SHA-256', salt, iterations: 600000 },
    material,
    { name: 'AES-GCM', length: 256 },
    false,
    ['encrypt', 'decrypt'],
  );
}
export function Profile({
  tr,
  values,
  apply,
}: {
  tr: Tr;
  values: Record<string, string>;
  apply: (v: Record<string, string>) => void;
}) {
  const [name, setName] = useState(''),
    [password, setPassword] = useState(''),
    [message, setMessage] = useState('');
  const key = prefix + name.trim();
  const list = useId();
  const labels = useEditorLabels();
  const [names, setNames] = useState<string[]>(savedNames);
  const [busy, setBusy] = useState(false);
  // A profile may still be decrypting after the user changes documents or
  // manually corrects a field. Never apply the older snapshot in that case.
  const latest = useRef<typeof values>();
  useLayoutEffect(() => {
    latest.current = values;
    return () => {
      latest.current = undefined;
    };
  }, [values]);
  const act = async (action: 'store' | 'unlock' | 'delete') => {
    if (busy) return;
    setBusy(true);
    setMessage('');
    try {
      if (action === 'store') {
        const salt = crypto.getRandomValues(new Uint8Array(16)),
          iv = crypto.getRandomValues(new Uint8Array(12));
        const ciphertext = await crypto.subtle.encrypt(
          { name: 'AES-GCM', iv },
          await derive(password, salt),
          new TextEncoder().encode(JSON.stringify(values)),
        );
        if (latest.current !== values) {
          setMessage(labels.stale);
          return;
        }
        if (localStorage.getItem(key) && !window.confirm(tr('tool.store') + ' · ' + name + '?')) return;
        localStorage.setItem(
          key,
          JSON.stringify({ salt: encode(salt), iv: encode(iv), ciphertext: encode(new Uint8Array(ciphertext)) }),
        );
      } else {
        const record = localStorage.getItem(key);
        const saved = JSON.parse(record ?? 'null');
        const data = await crypto.subtle.decrypt(
          { name: 'AES-GCM', iv: new Uint8Array(saved.iv) },
          await derive(password, new Uint8Array(saved.salt)),
          new Uint8Array(saved.ciphertext),
        );
        if (latest.current !== values || record !== localStorage.getItem(key)) {
          setMessage(labels.stale);
          return;
        }
        if (action === 'delete') {
          if (!window.confirm(tr('tool.delete') + ' · ' + name + '?')) return;
          localStorage.removeItem(key);
        } else {
          const fields = JSON.parse(new TextDecoder().decode(data));
          if (!Object.keys(values).some((field) => Object.hasOwn(fields, field))) {
            setMessage(labels.unmatched);
            return;
          }
          apply(
            Object.fromEntries(Object.entries(values).map(([k, v]) => [k, Object.hasOwn(fields, k) ? fields[k] : v])),
          );
        }
      }
      setNames(savedNames());
      setMessage(tr('status.completed'));
    } catch {
      setMessage(tr('tool.locked'));
    } finally {
      setBusy(false);
      setPassword('');
    }
  };
  return (
    <details aria-busy={busy}>
      <summary>{tr('tool.profile')}</summary>
      <label>
        {tr('tool.profileName')}
        <input
          autoComplete="off"
          list={list}
          disabled={busy}
          value={name}
          onChange={(e) => {
            setName(e.target.value);
            setPassword('');
            setMessage('');
          }}
        />
        <datalist id={list}>
          {names.map((saved) => (
            <option key={saved} value={saved} />
          ))}
        </datalist>
      </label>
      <label>
        {tr('tool.password')}
        <input
          type="password"
          disabled={busy}
          autoComplete="new-password"
          value={password}
          onChange={(e) => {
            setPassword(e.target.value);
            setMessage('');
          }}
        />
      </label>
      <div className="line">
        {(['store', 'unlock', 'delete'] as const).map((id) => (
          <button
            key={id}
            className="button secondary"
            disabled={busy || !name.trim() || password.length < 10}
            onClick={() => void act(id)}
          >
            {tr(`tool.${id}`)}
          </button>
        ))}
        <span role="status">{busy ? tr('tool.working') : message}</span>
      </div>
    </details>
  );
}
