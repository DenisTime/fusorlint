// The notes the web app has shown, kept in the page. This file imports no library.
const shown = {
  notes: [] as string[],
  add(note: string) {
    this.notes.push(note);
  },
  getLogs() {
    return [...this.notes];
  },
};

export function remember(note: string) {
  shown.add(note);
}

export function history() {
  return shown.getLogs();
}
