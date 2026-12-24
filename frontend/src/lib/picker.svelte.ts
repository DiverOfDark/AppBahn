// The list of what can be created, which "New", the N key and the command
// palette open for a namespace.

export const picker = $state({
  open: false,
  /** The namespace what is picked is created in. */
  namespace: "",
  show(namespace: string): void {
    picker.namespace = namespace;
    picker.open = true;
  },
});

/** The address of the form of a new instance of `template` in
 * `namespace`. */
export function createAddress(template: string, namespace: string): string {
  return `/create?template=${encodeURIComponent(template)}&namespace=${encodeURIComponent(namespace)}`;
}
