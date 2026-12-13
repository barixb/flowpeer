#[link(name="kernel32",kind="raw-dylib")]
unsafe extern "system" {fn GetCurrentProcessId()->u32;}
#[link(name="user32",kind="raw-dylib")]
unsafe extern "system" {fn GetMessageTime()->i32;}
fn main(){println!("raw_import_pid={} message_time={}",unsafe{GetCurrentProcessId()},unsafe{GetMessageTime()});}
