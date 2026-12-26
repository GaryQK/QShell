/**
 * Removes control characters from text that goes to a terminal. A web page can
 * hide them in what it puts on the clipboard. Escape sequences could end the
 * shell's paste mode early, and the rest would then run as typed commands.
 */
export function cleanPaste(text: string): string {
  return text.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/g, "");
}

/** Whether a shell could run part of the text before the user presses Enter. */
export const hasSeveralLines = (text: string) => /[\r\n]/.test(text.trim());
