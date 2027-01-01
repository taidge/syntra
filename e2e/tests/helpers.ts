import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { APIRequestContext, expect, test } from '@playwright/test';

const API_BASE = '/api/v1';

export interface AuthUser {
  token: string;
  userId: string;
  username: string;
  email: string;
}

export async function registerUser(
  request: APIRequestContext,
  username: string,
  email: string,
  password: string
): Promise<AuthUser> {
  const start = Date.now();
  const response = await request.post(`${API_BASE}/auth/register`, {
    data: { username, email, password },
  });
  if (process.env.SYNTRA_DATABASE_TRACE) {
    test.info().annotations.push({type:'registration', description:JSON.stringify({
      start, received:Date.now(), requestId:response.headers()['x-request-id'], status:response.status()
    })});
  }
  expect(response.ok(), response.ok() ? undefined : `Registration failed (${response.status()}): ${await response.text()}`).toBeTruthy();
  const body = await response.json();
  expect(body.success).toBe(true);
  return {
    token: body.data.token,
    userId: body.data.user.id,
    username: body.data.user.username,
    email: body.data.user.email,
  };
}

export async function loginUser(
  request: APIRequestContext,
  email: string,
  password: string
): Promise<AuthUser> {
  const response = await request.post(`${API_BASE}/auth/login`, {
    data: { email, password },
  });
  expect(response.ok()).toBeTruthy();
  const body = await response.json();
  return {
    token: body.data.token,
    userId: body.data.user.id,
    username: body.data.user.username,
    email: body.data.user.email,
  };
}

export function authHeaders(token: string) {
  return {
    Authorization: `Bearer ${token}`,
  };
}

export async function queuedExport(request: APIRequestContext, headers: Record<string, string>,
  file_id: string, target_format: string) {
  const created = await request.post(API_BASE + '/convert', { headers, data: { file_id, target_format } });
  expect(created.status()).toBe(201);
  const endpoint = API_BASE + '/convert/' + (await created.json()).data.id;
  const status = async () => (await (await request.get(endpoint, { headers })).json()).data;
  await expect.poll(async () => (await status()).status, { timeout: 15_000 }).toMatch(/^(completed|failed)$/);
  return { job: await status(), download: await request.get(endpoint + '/download', { headers }) };
}

export async function createDocument(
  request: APIRequestContext,
  token: string,
  name: string,
  docType: 'writer' | 'calc' | 'slides' | 'whiteboard',
  parentId?: string
): Promise<any> {
  const response = await request.post(`${API_BASE}/documents`, {
    headers: authHeaders(token),
    data: { name, document_type: docType, parent_id: parentId || null },
  });
  const body = await response.json();
  return { response, body };
}

export async function createFolder(
  request: APIRequestContext,
  token: string,
  name: string,
  parentId?: string
): Promise<any> {
  const response = await request.post(`${API_BASE}/folders`, {
    headers: authHeaders(token),
    data: { name, parent_id: parentId || null },
  });
  const body = await response.json();
  return { response, body };
}

// Workers and parallel CI shards must never share accounts.
export function uniqueUsername(): string {
  return 'user_' + randomBytes(10).toString('hex');
}

export function uniqueEmail(): string {
  return uniqueUsername() + '@test.com';
}

export function readExportedSheet(bytes: Buffer, sheetIndex = 1) {
    const python = process.platform === 'win32' ? 'python' : 'python3';
    return JSON.parse(execFileSync(python, [join(__dirname, 'read-calc-xlsx.py'), String(sheetIndex)],
        { input: bytes, encoding: 'utf8' }));
}
