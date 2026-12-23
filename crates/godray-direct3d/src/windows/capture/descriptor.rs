use godray_model::direct3d as md;

const PAGE_SHIFT: u32 = 6;
const PAGE_SIZE: usize = 1 << PAGE_SHIFT;
const PAGE_MASK: u32 = (1 << PAGE_SHIFT) - 1;

#[derive(Default)]
pub(super) struct Slots {
    pages: Vec<Option<Box<[Option<md::Descriptor>]>>>,
}

impl Slots {
    pub(super) fn get(&self, index: u32) -> Option<&md::Descriptor> {
        let page = self.pages.get((index >> PAGE_SHIFT) as usize)?;
        let slot = page.as_ref()?.get((index & PAGE_MASK) as usize)?;
        slot.as_ref()
    }

    pub(super) fn set(&mut self, index: u32, descriptor: Option<md::Descriptor>) {
        let page_index = (index >> PAGE_SHIFT) as usize;
        let offset = (index & PAGE_MASK) as usize;
        let Some(descriptor) = descriptor else {
            if let Some(page) = self.pages.get_mut(page_index)
                && let Some(page) = page.as_mut()
            {
                page[offset] = None;
            }
            return;
        };
        if page_index >= self.pages.len() {
            self.pages.resize_with(page_index + 1, || None);
        }
        let page =
            self.pages[page_index].get_or_insert_with(|| vec![None; PAGE_SIZE].into_boxed_slice());
        page[offset] = Some(descriptor);
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, &md::Descriptor)> + '_ {
        self.pages
            .iter()
            .enumerate()
            .flat_map(|(page_index, page)| {
                page.as_deref().into_iter().flat_map(move |page| {
                    page.iter().enumerate().filter_map(move |(offset, slot)| {
                        slot.as_ref().map(|descriptor| {
                            (
                                ((page_index as u32) << PAGE_SHIFT) | offset as u32,
                                descriptor,
                            )
                        })
                    })
                })
            })
    }

    pub(super) fn visit_range(
        &self,
        start: u32,
        end: u32,
        mut visit: impl FnMut(u32, &md::Descriptor),
    ) {
        if start >= end {
            return;
        }
        let first_page = (start >> PAGE_SHIFT) as usize;
        let last_index = end - 1;
        let last_page = (last_index >> PAGE_SHIFT) as usize;
        for (page_index, page) in self
            .pages
            .iter()
            .enumerate()
            .take(last_page + 1)
            .skip(first_page)
        {
            let Some(page) = page.as_deref() else {
                continue;
            };
            let base = (page_index as u32) << PAGE_SHIFT;
            let first_offset = if page_index == first_page {
                (start & PAGE_MASK) as usize
            } else {
                0
            };
            let last_offset = if page_index == last_page {
                (last_index & PAGE_MASK) as usize
            } else {
                PAGE_SIZE - 1
            };
            for (offset, slot) in page
                .iter()
                .enumerate()
                .take(last_offset + 1)
                .skip(first_offset)
            {
                if let Some(descriptor) = slot {
                    visit(base | offset as u32, descriptor);
                }
            }
        }
    }
}
