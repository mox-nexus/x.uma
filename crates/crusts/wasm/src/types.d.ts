/** The action a match ended in, as the config wrote it. Frozen. */
export interface Action {
  /** Its position among the config's actions. */
  readonly index: number;
  /** The name of its `TypedExtensionConfig`, which two actions may share. */
  readonly name: string;
  /** Its type, without the `type.googleapis.com/` prefix. */
  readonly type_url: string;
  /** Its fields in protojson. A field at its default value is left out. */
  readonly config: Readonly<Record<string, unknown>>;
}

/**
 * How a match ended. Later versions may add a `kind`; treat one you do not
 * know as not an action. `undecided` means a value the rules mark `required`
 * was absent.
 */
export type ActionMatchResult =
  | {
      readonly kind: "action";
      readonly action: Action;
      /** Whether the action came from an `onNoMatch`, at any level. */
      readonly fallback: boolean;
    }
  | {
      readonly kind: "no_match" | "undecided";
      readonly action: null;
      readonly fallback: false;
    };

/** What one rule did. */
export interface TraceStep {
  /** The rule's position in its list, or the attempt's in a tree. */
  readonly rule: number;
  readonly result: "matched" | "no_match" | "undecided";
  /** Text for a person. Its wording may change in any version. */
  readonly detail: string;
}

/** A match and what each rule did on the way to it. */
export interface Trace {
  /** What `match` returns for the same context. */
  readonly result: ActionMatchResult;
  /**
   * One step per rule tried, in order. Where a tree tried one entry and it
   * holds a matcher, these are that matcher's steps.
   */
  readonly steps: readonly TraceStep[];
}

/** Thrown by `fromConfig`: the config is wrong. Check `name`, not `instanceof`. */
export interface LoadError extends Error {
  name: "LoadError";
  /**
   * What went wrong, to branch on: `UNKNOWN_DOMAIN`, `DOCUMENT_INVALID`,
   * `UNKNOWN_TYPE_URL`, `INCOMPATIBLE_TYPES`, `INVALID_PATTERN`,
   * `LIMIT_EXCEEDED`, `UNSUPPORTED`. Later versions may add more.
   */
  reason: string;
  /** The values the message mentions. */
  metadata: Record<string, unknown>;
}

/** Thrown by `match` and `trace`: the value is not the domain's context. */
export interface ContextError extends Error {
  name: "ContextError";
  reason: "CONTEXT_INVALID";
  /** The values the message mentions. */
  metadata: Record<string, unknown>;
}
