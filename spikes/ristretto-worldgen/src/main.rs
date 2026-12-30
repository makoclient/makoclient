#![recursion_limit = "256"]

use ristretto_gc::GarbageCollector;
use ristretto_vm::{ConfigurationBuilder, Error, ShareMode, VM, parse_memory_size};
use std::error::Error as StdError;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

type Fallible<T> = Result<T, Box<dyn StdError + Send + Sync>>;

fn main() -> Fallible<()> {
    ristretto_vm::tune_native_allocator();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .thread_stack_size(8 * 1024 * 1024)
        .enable_all()
        .build()?;
    let code = runtime.block_on(run())?;
    std::io::stdout().flush()?;
    std::process::exit(code)
}

async fn run() -> Fallible<i32> {
    let start = Instant::now();
    let mut args = std::env::args().skip(1);
    let heap = parse_memory_size(&args.next().ok_or("usage: HEAP JAR [-Dk=v] [ARGS]")?)?;
    let jar = PathBuf::from(args.next().ok_or("missing jar")?);
    let (java_home, version, _) =
        ristretto_classloader::runtime::version_class_loader(ristretto_classloader::JAVA_21_VERSION)
            .await?;
    eprintln!("[harness] class library {version} at {}", java_home.display());
    let gc = GarbageCollector::with_config(
        ristretto_gc::ConfigurationBuilder::new()
            .max_heap_bytes(heap)
            .build(),
    );
    let mut builder = ConfigurationBuilder::new()
        .java_home(java_home)
        .jar(jar)
        .max_heap_size(heap)
        .garbage_collector(gc)
        .allow_native_memory_access(true)
        .share_mode(ShareMode::Auto)
        .interpreted(std::env::var_os("SPIKE_INTERPRETED").is_some());
    let mut main_args = Vec::new();
    for arg in args {
        match arg.strip_prefix("-D").and_then(|p| p.split_once('=')) {
            Some((key, value)) => builder = builder.add_system_property(key, value),
            None => main_args.push(arg),
        }
    }
    let vm = VM::new(builder.build()?).await?;
    eprintln!("[harness] vm ready after {} ms", start.elapsed().as_millis());
    let result = match vm.invoke_main(main_args.as_slice()).await {
        Ok(_) => vm.wait_for_non_daemon_threads().await.map(|_| ()),
        Err(error) => Err(error),
    };
    eprintln!("[harness] main ended after {} ms", start.elapsed().as_millis());
    if std::env::var_os("SPIKE_DUMP_CDS").is_some() {
        match vm.dump_default_class_data_archive().await {
            Ok(_) => eprintln!("[harness] class archive written"),
            Err(error) => eprintln!("[harness] class archive failed: {error}"),
        }
    }
    match result {
        Ok(()) => Ok(0),
        Err(Error::Exit(code)) => Ok(code),
        Err(error) => {
            eprintln!("[harness] failure: {error}\n{error:?}");
            Ok(1)
        }
    }
}
