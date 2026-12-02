//! POSIX binary search trees with caller-owned keys.

use core::{
    ffi::{c_int, c_void},
    mem::size_of,
    ptr,
};

use super::{array::Compare, free, malloc};

#[repr(C)]
struct Node {
    // POSIX permits callers to read the key through a pointer to the node.
    key: *const c_void,
    left: *mut Node,
    right: *mut Node,
    parent: *mut Node,
}

#[derive(Clone, Copy)]
#[repr(i32)]
pub enum Visit {
    Preorder = 0,
    Postorder = 1,
    Endorder = 2,
    Leaf = 3,
}

/// # Safety
/// A non-null root slot must point to a valid tree or contain null. The
/// comparison function must provide a consistent ordering without mutating
/// the tree, and the key and stored elements must be valid for it.
#[no_mangle]
pub unsafe extern "C" fn tfind(
    key: *const c_void,
    root: *const *mut c_void,
    compare: Compare,
) -> *mut c_void {
    if root.is_null() {
        return ptr::null_mut();
    }
    let (link, _) = unsafe { find_link(key, root.cast(), compare) };
    unsafe { link.read().cast() }
}

/// # Safety
/// The arguments must meet the requirements of [tfind]. The root slot must
/// also be writable. An inserted key must remain valid and retain its order
/// until it is removed.
#[no_mangle]
pub unsafe extern "C" fn tsearch(
    key: *const c_void,
    root: *mut *mut c_void,
    compare: Compare,
) -> *mut c_void {
    if root.is_null() {
        return ptr::null_mut();
    }
    let (link, parent) = unsafe { find_link(key, root.cast(), compare) };
    let node = unsafe { link.read() };
    if !node.is_null() {
        return node.cast();
    }
    let node = malloc(size_of::<Node>()).cast::<Node>();
    if !node.is_null() {
        unsafe {
            node.write(Node {
                key,
                left: ptr::null_mut(),
                right: ptr::null_mut(),
                parent,
            });
            link.cast_mut().write(node);
        }
    }
    node.cast()
}

/// # Safety
/// The arguments must meet the requirements of [tfind]. The root slot must
/// also be writable. Previously returned nodes must not be used after deletion.
#[no_mangle]
pub unsafe extern "C" fn tdelete(
    key: *const c_void,
    root: *mut *mut c_void,
    compare: Compare,
) -> *mut c_void {
    if root.is_null() {
        return ptr::null_mut();
    }
    let (link, parent) = unsafe { find_link(key, root.cast(), compare) };
    let mut link = link.cast_mut();
    let mut node = unsafe { link.read() };
    if node.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        if !(*node).left.is_null() && !(*node).right.is_null() {
            // Replace the key with its in-order successor, then unlink the
            // successor. The successor has no left child.
            let target = node;
            link = ptr::addr_of_mut!((*target).right);
            node = link.read();
            while !(*node).left.is_null() {
                link = ptr::addr_of_mut!((*node).left);
                node = link.read();
            }
            (*target).key = (*node).key;
        }
        let child = if (*node).left.is_null() {
            (*node).right
        } else {
            (*node).left
        };
        link.write(child);
        if !child.is_null() {
            (*child).parent = (*node).parent;
        }
        free(node.cast());
    }
    if parent.is_null() {
        // Root deletion is reported by an unspecified non-null pointer.
        ptr::dangling_mut::<Node>().cast()
    } else {
        parent.cast()
    }
}

/// Shared read-only lookup of the slot holding an existing or missing node.
unsafe fn find_link(
    key: *const c_void,
    mut link: *const *mut Node,
    compare: Compare,
) -> (*const *mut Node, *mut Node) {
    let mut parent = ptr::null_mut();
    loop {
        let node = unsafe { link.read() };
        if node.is_null() {
            return (link, parent);
        }
        link = match unsafe { compare(key, (*node).key) } {
            order if order < 0 => unsafe { ptr::addr_of!((*node).left) },
            0 => return (link, parent),
            _ => unsafe { ptr::addr_of!((*node).right) },
        };
        parent = node;
    }
}

/// # Safety
/// A non-null root must be a live node. The visitor must not modify the tree.
#[no_mangle]
pub unsafe extern "C" fn twalk(
    root: *const c_void,
    visit: unsafe extern "C" fn(*const c_void, Visit, c_int),
) {
    let root = root.cast::<Node>().cast_mut();
    if root.is_null() {
        return;
    }
    unsafe {
        let mut node = root;
        let mut previous = (*node).parent;
        let mut depth = 0;
        loop {
            let Node { left, right, parent, .. } = node.read();
            if left.is_null() && right.is_null() {
                visit(node.cast(), Visit::Leaf, depth);
            } else {
                if previous == parent {
                    visit(node.cast(), Visit::Preorder, depth);
                    if !left.is_null() {
                        (previous, node) = (node, left);
                        depth += 1;
                        continue;
                    }
                }
                if previous != right {
                    visit(node.cast(), Visit::Postorder, depth);
                    if !right.is_null() {
                        (previous, node) = (node, right);
                        depth += 1;
                        continue;
                    }
                }
                visit(node.cast(), Visit::Endorder, depth);
            }
            if node == root {
                return;
            }
            (previous, node) = (node, parent);
            depth -= 1;
        }
    }
}
