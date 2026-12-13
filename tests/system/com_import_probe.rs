//! Does not initialize COM or create a window: tests a process ID helper only.
#[cfg_attr(raw_import,link(name="ole32",kind="raw-dylib"))]
#[cfg_attr(not(raw_import),link(name="ole32"))]
unsafe extern "system"{fn CoGetCurrentProcess()->u32;}
fn main(){println!("com_process_id={}",unsafe{CoGetCurrentProcess()});}
