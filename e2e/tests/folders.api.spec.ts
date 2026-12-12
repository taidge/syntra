import { test, expect } from '@playwright/test';
import { registerUser, authHeaders, createFolder, createDocument, uniqueEmail, uniqueUsername } from './helpers';

test.describe('Folders API @api', () => {
  let token: string;
  let userId: string;

  test.beforeEach(async ({ request }) => {
    const user = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Test@12345');
    token = user.token;
    userId = user.userId;
  });

  test('should create a folder', async ({ request }) => {
    const { response, body } = await createFolder(request, token, 'My Folder');
    expect(response.status()).toBe(201);
    expect(body.success).toBe(true);
    expect(body.data.name).toBe('My Folder');
    expect(body.data.is_folder).toBe(true);
    expect(body.data.id).toBeTruthy();
    expect(body.data.size).toBe(0);
    expect(body.data.is_trashed).toBe(false);
  });

  test('should get folder by id', async ({ request }) => {
    const { body: created } = await createFolder(request, token, 'Fetch Folder');
    const folderId = created.data.id;

    const response = await request.get(`/api/v1/folders/${folderId}`, {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);
    const body = await response.json();
    expect(body.data.id).toBe(folderId);
    expect(body.data.name).toBe('Fetch Folder');
    expect(body.data.is_folder).toBe(true);
  });

  test('should return 404 for nonexistent folder', async ({ request }) => {
    const fakeId = '00000000-0000-0000-0000-000000000000';
    const response = await request.get(`/api/v1/folders/${fakeId}`, {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(404);
  });

  test('should create nested folder', async ({ request }) => {
    const { body: parent } = await createFolder(request, token, 'Parent Folder');
    const parentId = parent.data.id;

    const { response, body } = await createFolder(request, token, 'Child Folder', parentId);
    expect(response.status()).toBe(201);
    expect(body.data.name).toBe('Child Folder');
    expect(body.data.parent_id).toBe(parentId);
  });

  test('should list folder children', async ({ request }) => {
    const { body: parent } = await createFolder(request, token, 'Parent');
    const parentId = parent.data.id;

    // Create children
    await createFolder(request, token, 'Sub Folder', parentId);
    await createDocument(request, token, 'Sub Doc', 'writer', parentId);

    const response = await request.get(`/api/v1/folders/${parentId}/children`, {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);
    const body = await response.json();
    expect(body.success).toBe(true);
    expect(body.data.length).toBe(2);
    // Folders should come first (sorted by is_folder DESC, name ASC)
    expect(body.data[0].is_folder).toBe(true);
    expect(body.data[0].name).toBe('Sub Folder');
  });

  test('should rename a folder', async ({ request }) => {
    const { body: created } = await createFolder(request, token, 'Old Name');
    const folderId = created.data.id;

    const response = await request.put(`/api/v1/folders/${folderId}`, {
      headers: authHeaders(token),
      data: { name: 'New Name' },
    });
    expect(response.status()).toBe(200);

    // Verify rename
    const getResp = await request.get(`/api/v1/folders/${folderId}`, {
      headers: authHeaders(token),
    });
    const body = await getResp.json();
    expect(body.data.name).toBe('New Name');
  });

  test('should delete (trash) a folder', async ({ request }) => {
    const { body: created } = await createFolder(request, token, 'Delete Me');
    const folderId = created.data.id;

    const response = await request.delete(`/api/v1/folders/${folderId}`, {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);

    // The owner can still inspect a trashed folder by ID.
    const getResp = await request.get(`/api/v1/folders/${folderId}`, {
      headers: authHeaders(token),
    });
    expect(getResp.status()).toBe(200);
    expect((await getResp.json()).data).toMatchObject({ id: folderId, is_trashed: true });
  });

  test('should trash children when trashing parent folder', async ({ request }) => {
    const { body: parent } = await createFolder(request, token, 'Parent To Trash');
    const parentId = parent.data.id;

    const { body: child } = await createFolder(request, token, 'Child To Trash', parentId);
    const childId = child.data.id;
    const checkChild = async (trashed: boolean) => {
      const found = await request.get(`/api/v1/folders/${childId}`, {
        headers: authHeaders(token),
      });
      expect(found.status()).toBe(200);
      expect((await found.json()).data).toMatchObject({
        id: childId, parent_id: parentId, is_trashed: trashed,
      });
    };

    // Delete parent
    const response = await request.delete(`/api/v1/folders/${parentId}`, {
      headers: authHeaders(token),
    });
    expect(response.status()).toBe(200);

    // Children should be empty (all trashed)
    const childResp = await request.get(`/api/v1/folders/${parentId}/children`, {
      headers: authHeaders(token),
    });
    expect(childResp.status()).toBe(200);
    expect((await childResp.json()).data).toHaveLength(0);
    await checkChild(true);

    const restore = await request.post(`/api/v1/trash/${parentId}/restore`, {
      headers: authHeaders(token),
    });
    expect(restore.status()).toBe(200);
    await checkChild(false);
  });

  test('should reject unauthenticated folder creation', async ({ request }) => {
    const response = await request.post('/api/v1/folders', {
      data: { name: 'Unauth Folder', parent_id: null },
    });
    expect(response.status()).toBe(401);
  });
});
