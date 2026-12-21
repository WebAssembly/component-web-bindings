[Exposed=*]
interface Object {};

[Exposed=*]
interface Error {
  readonly attribute DOMString name;
  readonly attribute DOMString message;
};

// Normally typed arrays map to list<foo>, but some APIs use typed arrays as
// out params, or are expected to be large enough that we shouldn't be eagerly
// copying their data over to the wasm side anyway (e.g. ImageData). So we
// generate resource type versions as well that we can choose to use instead.
// See typedef_override in ir2wit/mod.rs.

[Exposed=*]
interface Int8Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  byte? at(long index);
  undefined set(Int8Array array, optional unsigned long offset);
  Int8Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Uint8Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  octet? at(long index);
  undefined set(Uint8Array array, optional unsigned long offset);
  Uint8Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Uint8ClampedArray {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  octet? at(long index);
  undefined set(Uint8Array array, optional unsigned long offset);
  Uint8Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Int16Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  short? at(long index);
  undefined set(Int16Array array, optional unsigned long offset);
  Int16Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Uint16Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  unsigned short? at(long index);
  undefined set(Uint16Array array, optional unsigned long offset);
  Uint16Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Int32Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  long? at(long index);
  undefined set(Int32Array array, optional unsigned long offset);
  Int32Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Uint32Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  unsigned long? at(long index);
  undefined set(Uint32Array array, optional unsigned long offset);
  Uint32Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Float16Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  unrestricted float? at(long index);
  undefined set(Float32Array array, optional unsigned long offset);
  Float32Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Float32Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  unrestricted float? at(long index);
  undefined set(Float32Array array, optional unsigned long offset);
  Float32Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface Float64Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  unrestricted double? at(long index);
  undefined set(Float64Array array, optional unsigned long offset);
  Float64Array slice(optional unsigned long start, optional unsigned long end);
};

[Exposed=*]
interface BigInt64Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  bigint? at(long index);
  undefined set(BigInt64Array array, optional unsigned long offset);
  BigInt64Array slice(optional unsigned long start, optional unsigned long end);
};

// TODO: `at` cannot return values >= 2^63 because bigint maps to s64.
[Exposed=*]
interface BigUint64Array {
  constructor(unsigned long length);
  readonly attribute unsigned long length;
  bigint? at(long index);
  undefined set(BigUint64Array array, optional unsigned long offset);
  BigUint64Array slice(optional unsigned long start, optional unsigned long end);
};
