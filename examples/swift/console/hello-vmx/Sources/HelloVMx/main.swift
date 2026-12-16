import VMx

struct Note: Equatable {
    let title: String
}

let hub = MessageHub()
let dispatcher = ImmediateDispatcher.shared

func makeNote(_ name: String, _ title: String) throws -> ComponentVMOf<Note> {
    try ComponentVMOf<Note>.builder()
        .name(name)
        .model(Note(title: title))
        .services(hub: hub, dispatcher: dispatcher)
        .build()
}

let notes = [
    try makeNote("rust-roadmap", "Rust flavor parity"),
    try makeNote("release-plan", "Publish package channels"),
    try makeNote("docs", "Refresh diagrams and wiki"),
]

let notesVM = try CompositeVM<ComponentVMOf<Note>>.builder()
    .name("notes")
    .services(hub: hub, dispatcher: dispatcher)
    .children { notes }
    .current { $0.first }
    .build()
try notesVM.construct()

let rustNotes = FilteredCompositeVM(notesVM) { $0.model.title.lowercased().contains("rust") }

let command = RelayCommand(task: { print("Hello from VMx Swift") }, predicate: nil, triggers: [])
command.execute()

print("notes constructed with \(notesVM.count) notes")
print("current: \(notesVM.current?.name ?? "")")
print("rust search matches: \(rustNotes.visibleCount)")
notesVM.dispose()
