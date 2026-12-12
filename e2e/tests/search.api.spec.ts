import { randomUUID } from 'node:crypto';
import { test, expect } from '@playwright/test';
import { registerUser, authHeaders, createDocument, uniqueEmail, uniqueUsername } from './helpers';

function withParagraph(model: Record<string, unknown>, runs: { text: string; bold?: boolean }[]) {
  return { ...model, body: [{
    type: 'Paragraph', id: randomUUID(), runs, alignment: 'Left', indent_level: 0,
    spacing: { before: 0, after: 8, line_height: 1.15 },
  }] };
}

test.describe('Search API @api', () => {
  let token: string;

  test.beforeEach(async ({ request }) => {
    const user = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Test@12345');
    token = user.token;
  });

  test('should search documents by name', async ({ request }) => {
    // Create documents with distinctive names
    await createDocument(request, token, 'Alpha Report', 'writer');
    await createDocument(request, token, 'Beta Analysis', 'calc');
    await createDocument(request, token, 'Alpha Slides', 'slides');

    const response = await request.get('/api/v1/search?q=Alpha', {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);
    const body = await response.json();
    expect(body.success).toBe(true);
    expect(body.data.results.length).toBe(2);
    expect(body.data.total).toBe(2);
    expect(body.data.page).toBe(1);
  });

  test('should search with doc type filter', async ({ request }) => {
    await createDocument(request, token, 'Gamma Report', 'writer');
    await createDocument(request, token, 'Gamma Sheet', 'calc');

    const response = await request.get('/api/v1/search?q=Gamma&document_type=writer', {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);
    const body = await response.json();
    expect(body.data.results.length).toBe(1);
    expect(body.data.results[0].document_type).toBe('writer');
  });

  test('should return empty results for non-matching query', async ({ request }) => {
    await createDocument(request, token, 'Some Doc', 'writer');

    const response = await request.get('/api/v1/search?q=zzzznonexistent', {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);
    const body = await response.json();
    expect(body.data.results.length).toBe(0);
    expect(body.data.total).toBe(0);
  });

  test('indexes visible runs, respects grants, and updates on restore and rename', async ({ request }) => {
    const headers = authHeaders(token);
    const peer = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Test@12345');
    const created = (await createDocument(request, token, 'Index sample', 'writer')).body.data;
    const path = `/api/v1/documents/${created.id}`;
    const lookup = async (q: string, actor = token, page = 1) => {
      const response = await request.get('/api/v1/search', {params: {q, page}, headers: authHeaders(actor)});
      expect(response.status()).toBe(200);
      return (await response.json()).data;
    };
    const save = async (content: unknown, version: number) => {
      const response = await request.put(path, {headers, data: {content, expected_version: version}});
      expect(response.status()).toBe(200);
    };
    await save(withParagraph(created.content, [{ text: 'quarter' }, { text: 'ly 春天 50% off_A', bold: true }]), 1);
    const result = await lookup('quarterly');
    expect(result.results[0].snippet).toBe('quarterly 春天 50% off_A\n\n\nIndex sample');
    for (const term of ['春', '春天', '%', '_', '% off']) expect((await lookup(term)).total).toBe(1);
    expect((await lookup('bold')).total).toBe(0);
    expect((await lookup('quarterly',token,3))).toMatchObject({results: [], total:1, page:3});
    expect((await lookup('quarterly',peer.token)).total).toBe(0);
    const share = await request.post('/api/v1/shares', {headers, data: {
      file_id:created.file_id, shared_with_user_id:peer.userId, permission:'read'
    }});
    expect(share.ok()).toBeTruthy();
    expect((await lookup('quarterly',peer.token)).total).toBe(1);
    await save(withParagraph(created.content, [{ text: 'second draft' }]), 2);
    expect((await lookup('quarterly')).total).toBe(0);
    const versions = (await (await request.get(path+'/versions',{headers})).json()).data;
    const previous = versions.find((v: {version_number: number}) => v.version_number === 2);
    expect(previous).toBeDefined();
    const restore = await request.post(path+'/restore/'+previous.id, {headers,data:{expected_version:3}});
    expect(restore.status()).toBe(200);
    expect((await lookup('quarterly')).total).toBe(1);
    expect((await lookup('second draft')).total).toBe(0);
    const renamed = await request.put('/api/v1/files/'+created.file_id,{headers,data:{name:'Renamed sample'}});
    expect(renamed.ok()).toBeTruthy();
    expect((await lookup('Renamed sample')).total).toBe(1);
    const trash = await request.delete(path, {headers});
    expect(trash.ok()).toBeTruthy();
    expect((await lookup('quarterly',peer.token)).total).toBe(0);
  });

  test('should reject search without query parameter', async ({ request }) => {
    const response = await request.get('/api/v1/search?q=', {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(400);
  });

  test('returns the full matching title or a bounded excerpt around a late Unicode body match', async ({ request }) => {
    const headers = authHeaders(token);
    const title = 'Winter ÜBER plan';
    const document = (await createDocument(request, token, title, 'writer')).body.data;
    const text = '前'.repeat(32_768) + 'İstanbul ÜBER 方案' + '后'.repeat(1_024);
    const saved = await request.put('/api/v1/documents/' + document.id, {
      headers, data: { expected_version: 1, content: withParagraph(document.content, [{ text }]) },
    });
    expect(saved.ok()).toBe(true);
    for (const [q, expected] of [
      ['über', title],
      ['über 方案', /^…前+İstanbul ÜBER 方案后+…$/],
      ['方案', /^…前+İstanbul ÜBER 方案后+…$/],
    ] as const) {
      const response = await request.get('/api/v1/search', { headers, params: { q } });
      expect(response.ok()).toBe(true);
      const { results, total } = (await response.json()).data;
      expect(total).toBe(1);
      expect(results[0].id).toBe(document.id);
      if (typeof expected === 'string') expect(results[0].snippet).toBe(expected);
      else expect(results[0].snippet).toMatch(expected);
      expect([...results[0].snippet].length).toBeLessThanOrEqual(163);
    }
  });

  test('should support pagination in search', async ({ request }) => {
    // Create enough docs for pagination
    for (let i = 0; i < 5; i++) {
      await createDocument(request, token, `Paginated Item ${i}`, 'writer');
    }

    const response = await request.get('/api/v1/search?q=Paginated&per_page=2&page=1', {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);
    const body = await response.json();
    expect(body.data.results.length).toBe(2);
    expect(body.data.per_page).toBe(2);
    expect(body.data.total).toBe(5);

    // Get page 2
    const page2Resp = await request.get('/api/v1/search?q=Paginated&per_page=2&page=2', {
      headers: authHeaders(token),
    });
    const page2Body = await page2Resp.json();
    expect(page2Body.data.results.length).toBe(2);
    expect(page2Body.data.page).toBe(2);
  });

  test('should not return trashed documents in search', async ({ request }) => {
    const { body: doc } = await createDocument(request, token, 'TrashedSearchDoc', 'writer');
    const docId = doc.data.id;

    // Delete the document
    await request.delete(`/api/v1/documents/${docId}`, {
      headers: authHeaders(token),
    });

    const response = await request.get('/api/v1/search?q=TrashedSearchDoc', {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);
    const body = await response.json();
    expect(body.data.results.length).toBe(0);
  });
});
