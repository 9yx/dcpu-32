//! Exercise the guest parser on each actual output and damaged copies.
mod executable;
fn main() {
    let dir = std::env::args_os().nth(1).unwrap();
    let mut count=0;
    for name in std::env::args().skip(2) {
        let mut bytes=std::fs::read(std::path::Path::new(&dir).join(&name)).unwrap();
        let image=executable::parse(&bytes).unwrap();
        assert_eq!(image.name,name.as_bytes());
        assert!(image.generation>0 && image.text_len>4096 && !image.data.is_empty());
        assert!(executable::parse(&bytes[1..]).is_none());
        for pos in [0,4,18,24,56,68,124,135,159,167,bytes.len()-56] {
            bytes[pos]^=0x80;
            assert!(executable::parse(&bytes).is_none(),"{name} at {pos}");
            bytes[pos]^=0x80;
        }
        count+=1;
    }
    assert!(count>0);
    println!("Verified {count} ELF files and rejected damaged variants");
}
