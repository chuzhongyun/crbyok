const DATABASE = "crbyok-account-v1";
const STORE = "identities";

type ProtectedIdentity = {
  id: string;
  key: CryptoKey;
  nonce: Uint8Array;
  publicKey: Uint8Array;
  ciphertext: ArrayBuffer;
};

function database(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1);
    request.onupgradeneeded = () =>
      request.result.createObjectStore(STORE, { keyPath: "id" });
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
    request.onblocked = () => reject(new Error("Identity storage is blocked"));
  });
}

function completed(transaction: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    transaction.oncomplete = () => resolve();
    transaction.onabort = () =>
      reject(
        transaction.error ?? new Error("Identity storage transaction aborted"),
      );
    transaction.onerror = () =>
      reject(transaction.error ?? new Error("Identity storage failed"));
  });
}

function validate(
  id: string,
  privateKey: Uint8Array,
  publicKey: Uint8Array,
): void {
  if (
    !id ||
    privateKey.length !== (id.endsWith(',"per_binding_v1"]') ? 96 : 160) ||
    publicKey.length !== 32
  )
    throw new Error("Invalid identity");
}

function associatedData(
  id: string,
  publicKey: Uint8Array,
): Uint8Array<ArrayBuffer> {
  const name = new TextEncoder().encode(id);
  const data = new Uint8Array(name.length + publicKey.length);
  data.set(name);
  data.set(publicKey, name.length);
  return data;
}

/** Encrypt the Noise secret with a non-extractable key stored by the browser. */
export async function saveIdentity(
  id: string,
  privateKey: Uint8Array,
  publicKey: Uint8Array,
): Promise<void> {
  validate(id, privateKey, publicKey);
  const key = await crypto.subtle.generateKey(
    { name: "AES-GCM", length: 256 },
    false,
    ["encrypt", "decrypt"],
  );
  const nonce = crypto.getRandomValues(new Uint8Array(12));
  const publicBytes = new Uint8Array(publicKey);
  const ciphertext = await crypto.subtle.encrypt(
    {
      name: "AES-GCM",
      iv: nonce,
      additionalData: associatedData(id, publicBytes),
    },
    key,
    new Uint8Array(privateKey),
  );
  const db = await database();
  try {
    const transaction = db.transaction(STORE, "readwrite");
    const done = completed(transaction);

    transaction.objectStore(STORE).put({
      id,
      key,
      nonce,
      publicKey: publicBytes,
      ciphertext,
    } satisfies ProtectedIdentity);
    await done;
  } finally {
    db.close();
  }
}

export async function loadIdentity(
  id: string,
): Promise<{ privateKey: Uint8Array; publicKey: Uint8Array } | undefined> {
  const db = await database();
  let record: ProtectedIdentity | undefined;
  try {
    const transaction = db.transaction(STORE, "readonly");
    const done = completed(transaction);
    const request = transaction.objectStore(STORE).get(id);
    record = await new Promise((resolve, reject) => {
      request.onsuccess = () =>
        resolve(request.result as ProtectedIdentity | undefined);
      request.onerror = () => reject(request.error);
    });
    await done;
  } finally {
    db.close();
  }
  if (!record) return undefined;
  if (
    !(record.key instanceof CryptoKey) ||
    record.key.extractable ||
    record.publicKey.length !== 32 ||
    record.nonce.length !== 12
  )
    throw new Error("Invalid protected identity");
  const plaintext = await crypto.subtle.decrypt(
    {
      name: "AES-GCM",
      iv: new Uint8Array(record.nonce),
      additionalData: associatedData(id, record.publicKey),
    },
    record.key,
    record.ciphertext,
  );
  const privateKey = new Uint8Array(plaintext);
  validate(id, privateKey, record.publicKey);
  return { privateKey, publicKey: new Uint8Array(record.publicKey) };
}

export async function removeIdentity(id: string): Promise<void> {
  const db = await database();
  try {
    const transaction = db.transaction(STORE, "readwrite");
    const done = completed(transaction);
    transaction.objectStore(STORE).delete(id);
    await done;
  } finally {
    db.close();
  }
}

export async function identityIds(): Promise<IDBValidKey[]> {
  const db = await database();
  try {
    const t = db.transaction(STORE);
    const done = completed(t);
    const req = t.objectStore(STORE).getAllKeys();
    await done;
    return req.result;
  } finally {
    db.close();
  }
}
