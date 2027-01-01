use std::io;

pub fn process_memory() -> Option<u64> {
    None
}

pub fn private_memory() -> Option<u64> {
    None
}

pub fn peak_memory() -> Option<u64> {
    None
}

pub fn total_memory() -> Option<u64> {
    None
}

pub fn cpu() -> Option<crate::Cpu> {
    None
}

pub fn system_version() -> Option<crate::SystemVersion> {
    None
}

pub fn current_cpu() -> Option<u32> {
    None
}

pub fn lower_current_thread() -> io::Result<()> {
    Ok(())
}

pub fn on_battery() -> bool {
    false
}

pub fn cores() -> Option<crate::cores::Cores> {
    None
}

pub fn memory_is_short() -> bool {
    false
}

pub fn release_system_heap() {}
