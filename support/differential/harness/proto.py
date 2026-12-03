"""Decodes protobuf bytes into a stable structural description.

The differential replay must compare `AvailableModels`/`GetUsableModels`
responses, which are protobuf. Comparing byte counts would fail for reasons
that are not behavior (the model list differs legitimately between builds),
and comparing raw bytes would fail on every run. Decoding without a schema
gives the field numbers, wire types and values — enough to catch a changed
message layout, which is what the frozen Cursor contract cares about.
"""

from __future__ import annotations

_WIRE_VARINT = 0
_WIRE_64BIT = 1
_WIRE_LENGTH = 2
_WIRE_32BIT = 5


class DecodeError(ValueError):
    pass


def _read_varint(data: bytes, index: int) -> tuple[int, int]:
    result = 0
    shift = 0
    while True:
        if index >= len(data):
            raise DecodeError("truncated varint")
        byte = data[index]
        index += 1
        result |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return result, index
        shift += 7
        if shift > 63:
            raise DecodeError("varint too long")


def decode_message(data: bytes, depth: int = 0) -> list[dict]:
    """Returns fields in wire order: {field, wire, value}.

    A length-delimited field whose bytes are themselves a well-formed message
    is described as a nested message; otherwise it becomes text when printable
    UTF-8, and a hex digest length when it is opaque binary.
    """
    if depth > 8:
        raise DecodeError("nesting too deep")
    fields: list[dict] = []
    index = 0
    while index < len(data):
        key, index = _read_varint(data, index)
        field_number = key >> 3
        wire_type = key & 0x07
        if field_number == 0:
            raise DecodeError("field number 0")
        if wire_type == _WIRE_VARINT:
            value, index = _read_varint(data, index)
            fields.append({"field": field_number, "wire": "varint", "value": value})
        elif wire_type == _WIRE_64BIT:
            if index + 8 > len(data):
                raise DecodeError("truncated 64-bit field")
            raw = data[index : index + 8]
            index += 8
            fields.append({"field": field_number, "wire": "64bit", "value": raw.hex()})
        elif wire_type == _WIRE_32BIT:
            if index + 4 > len(data):
                raise DecodeError("truncated 32-bit field")
            raw = data[index : index + 4]
            index += 4
            fields.append({"field": field_number, "wire": "32bit", "value": raw.hex()})
        elif wire_type == _WIRE_LENGTH:
            length, index = _read_varint(data, index)
            if index + length > len(data):
                raise DecodeError("truncated length-delimited field")
            raw = data[index : index + length]
            index += length
            fields.append(_describe_length_delimited(field_number, raw, depth))
        else:
            raise DecodeError(f"unsupported wire type {wire_type}")
    return fields


def _describe_length_delimited(field_number: int, raw: bytes, depth: int) -> dict:
    field = {"field": field_number, "wire": "length"}
    if raw:
        # Empty bytes are a valid empty message; describe them as such rather
        # than as an opaque zero-length blob.
        try:
            nested = decode_message(raw, depth + 1)
        except DecodeError:
            nested = None
        if nested is not None:
            field["message"] = nested
            return field
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            text = None
        if text is not None and text.isprintable():
            # Length is dropped for text fields: a UUID is not a behavior
            # change, and the normalized text already carries the identity.
            field["text"] = normalize_text(text)
        else:
            # Opaque bytes: keep the length only. A timestamp or UUID inside a
            # byte field would otherwise differ on every run.
            field["binary"] = True
            field["length"] = len(raw)
    return field


def normalize_text(text: str) -> str:
    # Import here: normalize imports this module, so a module-level import
    # would be circular.
    from .normalize import text as normalize

    return normalize(text)


def describe(data: bytes):
    """Decodes a whole response body; falls back to a size marker if invalid."""
    try:
        return decode_message(data)
    except DecodeError:
        return {"undecodable": True, "length": len(data)}
