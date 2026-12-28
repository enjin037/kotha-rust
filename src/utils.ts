export interface InterimWordSplit {
  lead: string;
  tail: string;
  hasText: boolean;
}

/**
 * Split streaming interim text into a solid leading phrase and a softer trailing
 * 2-word tail so live বাংলা + English speech sharpens progressively as words settle.
 */
export function splitInterimWords(text: string): InterimWordSplit {
  const trimmed = text.trim();
  if (!trimmed) {
    return { lead: "", tail: "", hasText: false };
  }
  const words = trimmed.split(/\s+/);
  if (words.length <= 2) {
    return { lead: "", tail: trimmed, hasText: true };
  }
  return {
    lead: words.slice(0, -2).join(" "),
    tail: words.slice(-2).join(" "),
    hasText: true,
  };
}
