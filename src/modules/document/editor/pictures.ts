import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { currentWorkspaceEnv } from "@/modules/workspace";
import type { StagedImage } from "../lib/types";

/** Picture files a Word document can hold everywhere (checked again, by
 * content, when they are staged). */
export const PICTURE_ACCEPT = "image/png,image/jpeg,image/gif,image/bmp";
const PICTURE_PATH = /\.(png|jpe?g|gif|bmp)$/i;

export const PICTURE_HINT =
  "Only PNG, JPEG, GIF and BMP pictures can be added to a Word document.";

export function isPicturePath(path: string): boolean {
  return PICTURE_PATH.test(path);
}

/** Sends a picture's bytes to the backend as a raw body (no JSON). */
export async function stageBlob(blob: Blob): Promise<StagedImage> {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  return invoke<StagedImage>("docx_stage_image", bytes);
}

export function stagePath(path: string): Promise<StagedImage> {
  return invoke<StagedImage>("docx_stage_image_path", {
    path,
    workspace: currentWorkspaceEnv(),
  });
}

export function releaseStaged(ids: string[]): void {
  if (ids.length) void invoke("docx_release_images", { ids }).catch(() => {});
}

/** Where the asset protocol serves a staged picture (owner-checked). */
export function stagedUrl(id: string): string {
  return `${convertFileSrc("staged")}?staged=${encodeURIComponent(id)}`;
}

/**
 * Pictures in a paste. Only when the clipboard holds no plain text: apps that
 * copy text (Word, Pages) often add a picture of it, which is not what a
 * paste of text means. A copied picture comes with no text.
 */
export function pastedPictures(data: DataTransfer | null): File[] {
  if (!data) return [];
  if (data.getData("text/plain").trim()) return [];
  return [...data.files].filter((f) => f.type.startsWith("image/"));
}
