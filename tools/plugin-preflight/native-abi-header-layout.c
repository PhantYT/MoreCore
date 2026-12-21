/* Compile-only C11 specimen of the proposed Rust AbiHeader, not an SDK header. */
#include <stddef.h>
#include <stdint.h>

typedef struct {
    uint32_t abi_major;
    uint32_t abi_minor;
    uint32_t struct_size;
    uint32_t reserved;
} morecore_abi_header_layout_fixture;

_Static_assert(sizeof(morecore_abi_header_layout_fixture) == 16, "ABI header size");
_Static_assert(_Alignof(morecore_abi_header_layout_fixture) == 4, "ABI header alignment");
_Static_assert(offsetof(morecore_abi_header_layout_fixture, abi_major) == 0, "abi_major offset");
_Static_assert(offsetof(morecore_abi_header_layout_fixture, abi_minor) == 4, "abi_minor offset");
_Static_assert(offsetof(morecore_abi_header_layout_fixture, struct_size) == 8, "struct_size offset");
_Static_assert(offsetof(morecore_abi_header_layout_fixture, reserved) == 12, "reserved offset");
