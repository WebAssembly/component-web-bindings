[Exposed=*]
interface Object {};

[Exposed=*]
interface Error {
  readonly attribute DOMString name;
  readonly attribute DOMString message;
};

typedef DOMString CSSOMString;
typedef Window WindowProxy;

// We represent all typed arrays and buffer-y things as resource types, because
// many web APIs depend on buffer identify, or use them as out params, etc., or
// it's simply unwise to eagerly copy all the data into wasm memory at function
// boundaries.
//
// The constructors for typed arrays allow you to construct typed arrays from
// either wasm or JS data. Data can be read into wasm memory using `subarray`,
// which here is typed exclusively as `sequence<byte>` to ensure that you don't
// get back another resource. Data can be set from either wasm memory or
// another typed array using `set`.

[Exposed=*]
interface ArrayBuffer {
  constructor(unsigned long length);
  readonly attribute unsigned long byteLength;
  ArrayBuffer slice(optional long begin, optional long end);
};

[Exposed=*]
interface DataView {
  constructor(ArrayBuffer buffer, optional unsigned long byteOffset, optional unsigned long byteLength);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
};

[Exposed=*]
interface Int8Array {
  constructor((unsigned long or sequence<byte> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<byte> or Int8Array) source, optional unsigned long offset);
  sequence<byte> subarray(optional long begin, optional long end);
};

[Exposed=*]
interface Uint8Array {
  constructor((unsigned long or sequence<octet> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<octet> or Uint8Array) source, optional unsigned long offset);
  sequence<octet> subarray(optional long begin, optional long end);
};

// No list type maps to Uint8ClampedArray, so subarray goes through the slow
// iterable path when lowering. Prefer a Uint8Array view over `buffer`.
[Exposed=*]
interface Uint8ClampedArray {
  constructor((unsigned long or sequence<octet> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<octet> or Uint8ClampedArray) source, optional unsigned long offset);
  sequence<octet> subarray(optional long begin, optional long end);
};

[Exposed=*]
interface Int16Array {
  constructor((unsigned long or sequence<short> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<short> or Int16Array) source, optional unsigned long offset);
  sequence<short> subarray(optional long begin, optional long end);
};

[Exposed=*]
interface Uint16Array {
  constructor((unsigned long or sequence<unsigned short> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<unsigned short> or Uint16Array) source, optional unsigned long offset);
  sequence<unsigned short> subarray(optional long begin, optional long end);
};

[Exposed=*]
interface Int32Array {
  constructor((unsigned long or sequence<long> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<long> or Int32Array) source, optional unsigned long offset);
  sequence<long> subarray(optional long begin, optional long end);
};

[Exposed=*]
interface Uint32Array {
  constructor((unsigned long or sequence<unsigned long> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<unsigned long> or Uint32Array) source, optional unsigned long offset);
  sequence<unsigned long> subarray(optional long begin, optional long end);
};

// No list type maps to Float16Array, so subarray goes through the slow
// iterable path when lowering. Prefer a Uint8Array view over `buffer`.
[Exposed=*]
interface Float16Array {
  constructor((unsigned long or sequence<unrestricted float> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<unrestricted float> or Float16Array) source, optional unsigned long offset);
  sequence<unrestricted float> subarray(optional long begin, optional long end);
};

[Exposed=*]
interface Float32Array {
  constructor((unsigned long or sequence<unrestricted float> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<unrestricted float> or Float32Array) source, optional unsigned long offset);
  sequence<unrestricted float> subarray(optional long begin, optional long end);
};

[Exposed=*]
interface Float64Array {
  constructor((unsigned long or sequence<unrestricted double> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<unrestricted double> or Float64Array) source, optional unsigned long offset);
  sequence<unrestricted double> subarray(optional long begin, optional long end);
};

[Exposed=*]
interface BigInt64Array {
  constructor((unsigned long or sequence<bigint> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<bigint> or BigInt64Array) source, optional unsigned long offset);
  sequence<bigint> subarray(optional long begin, optional long end);
};

// bigint maps to s64, so list<s64> is the closest we get. Values >= 2^63 wrap
// to negative but keep their bits. Lowering a BigUint64Array to list<s64> goes
// through the slow iterable path; prefer a Uint8Array view over `buffer`.
[Exposed=*]
interface BigUint64Array {
  constructor((unsigned long or sequence<bigint> or ArrayBuffer) source, optional unsigned long byteOffset, optional unsigned long length);
  readonly attribute ArrayBuffer buffer;
  readonly attribute unsigned long byteOffset;
  readonly attribute unsigned long byteLength;
  readonly attribute unsigned long length;
  undefined set((sequence<bigint> or BigUint64Array) source, optional unsigned long offset);
  sequence<bigint> subarray(optional long begin, optional long end);
};
